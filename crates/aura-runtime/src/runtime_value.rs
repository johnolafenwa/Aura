use std::any::Any;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::{c_void, OsStr};
use std::fmt;
use std::fs::{File as StdFile, OpenOptions};
use std::io::{self, BufRead, Read, Seek, Write};
use std::net::{
    Shutdown, SocketAddr, TcpListener as StdTcpListener, TcpStream as StdTcpStream, ToSocketAddrs,
    UdpSocket as StdUdpSocket,
};
use std::num::NonZeroUsize;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::process::{
    Child as StdChild, ChildStderr as StdChildStderr, ChildStdin as StdChildStdin,
    ChildStdout as StdChildStdout, Command as StdCommand, ExitStatus as StdExitStatus,
    Stdio as StdProcessStdio,
};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, Once, OnceLock, Weak};
use std::thread;
use std::time::{Duration as StdDuration, Instant};

use crate::array_elementwise;
use crate::array_layout::{self, ArrayBuf, Strides};
use crate::array_simd;
pub use crate::collection_index::{DictEntries, SetElements, SharedVec};
pub use crate::list_elements::ListElements;
use crate::native_runtime::{FieldRead, PlainLayout, UnionPayload};
use crate::queue_items::{PoppedPlain, QueueItems};
use base64::Engine as _;
use corosensei::stack::{DefaultStack, Stack};
use corosensei::{Coroutine, CoroutineResult, Yielder};
use httparse::{
    Request as HttpParseRequest, Response as HttpParseResponse, Status as HttpParseStatus,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{
    accept_with_config as websocket_accept_with_config, client_tls_with_config, Message, WebSocket,
};
use url::Url;

use crate::host_io::{self, AsRawFd, RawIo};
#[cfg(unix)]
use std::os::unix::net::{UnixListener as StdUnixListener, UnixStream as StdUnixStream};
// Windows has Unix domain sockets too, as ordinary sockets under another
// address family, and this crate gives them the standard library's shape.
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use uds_windows::{UnixListener as StdUnixListener, UnixStream as StdUnixStream};

use crate::bytes_codec::{self, BytesCodecError, BytesDataError, BytesResourceError};
use crate::diag::{Diagnostic, Result, Span};
use crate::integer::{IntegerBounds, IntegerKind, IntegerValue};
use crate::json_codec::{self, JsonCodecError, JsonValue};
use crate::randomness::{DeterministicRng, InvalidRandomRange};
use crate::runtime_config::{blocking_io_pool_config, BlockingIoPoolConfig};
use crate::runtime_reactor::{
    IdHashMap, IoInterest, ReactorHandle, ReactorSubscription, ReactorSubscriptionKey,
    RuntimeReactor, WaitKey,
};
use crate::tuple_types::TupleTypes;
use aura_core::types::Type;

#[path = "class_drop.rs"]
pub mod class_drop;
#[path = "generator.rs"]
mod generator;
#[path = "host_builtins.rs"]
pub mod host_builtins;
#[path = "http2.rs"]
pub mod http2;
#[path = "http_client.rs"]
pub mod http_client;
#[path = "image_host.rs"]
pub mod image_host;
#[path = "ordered_collections.rs"]
pub mod ordered_collections;
#[path = "regex_host.rs"]
pub mod regex_host;
#[path = "sync_host.rs"]
pub mod sync_host;
#[path = "tensor_host.rs"]
pub mod tensor_host;
#[path = "time_host.rs"]
pub mod time_host;

pub use crate::array_members::{ArrayCompareOp, ArrayMaskOp, ArrayPairOp, ArrayUnaryOp};
pub use generator::{
    capture_generator_drop_trap, generator_yield, run_isolated, running_generator_depth,
    without_generator_drop_close, GeneratorHooks, GeneratorValue, IsolatedFailure,
    DIRECT_GENERATOR_STACK_BYTES, DIRECT_RECOVER_STACK_BYTES, INTERPRETED_GENERATOR_STACK_BYTES,
};
pub(crate) use generator::{PendingGeneratorDropExit, WeakGeneratorValue};
pub use http_client::HttpResponseValue;
#[cfg(any(test, feature = "test-support"))]
pub use http_client::HttpSnapshot;
pub use sync_host::SyncValue;
pub use tensor_host::{TensorDevice, TensorValue};

type HttpHeaders = Vec<(String, String)>;
type HttpRequestHead = (usize, String, String, HttpHeaders, HttpBodyFraming);
type HttpRequestParts = (String, String, HttpHeaders, Vec<u8>);

pub const DIRECT_RUNTIME_TYPE_FIELD: &str = "\0aura:runtime-type";
pub const DIRECT_RUNTIME_TYPE_SEPARATOR: char = '\0';
pub const NANOS_PER_MILLISECOND: i128 = 1_000_000;
pub const NANOS_PER_SECOND: i128 = 1_000_000_000;
pub const NANOS_PER_MINUTE: i128 = 60 * NANOS_PER_SECOND;

pub fn validate_retry_runtime_policy(max_attempts: i32, initial_backoff: i128) -> Result<()> {
    if max_attempts < 1 {
        return Err(
            Diagnostic::coded("AU4003", "control.retry max_attempts must be at least 1")
                .with_help("pass max_attempts=1 to run the worker exactly once"),
        );
    }
    if initial_backoff < 0 {
        return Err(Diagnostic::coded(
            "AU4001",
            "control.retry initial_backoff cannot be negative",
        )
        .with_help("pass a zero or positive Duration"));
    }
    duration_to_host_timer(initial_backoff, "control.retry initial_backoff").map_err(|error| {
        Diagnostic::coded(
            "AU4001",
            format!(
                "control.retry initial_backoff is outside the host timer range: {}",
                error
            ),
        )
        .with_help("pass an initial_backoff representable by the current host timer")
    })?;
    Ok(())
}

pub fn next_retry_runtime_backoff(backoff: i128) -> Result<i128> {
    let next = backoff.checked_mul(2).ok_or_else(|| {
        Diagnostic::coded(
            "AU4002",
            "control.retry backoff overflowed the Duration range",
        )
    })?;
    duration_to_host_timer(next, "control.retry backoff").map_err(|error| {
        Diagnostic::coded(
            "AU4002",
            format!("control.retry backoff exceeded the host timer range: {error}"),
        )
    })?;
    Ok(next)
}

pub fn propagate_retry_task_cancellation() {
    if current_lightweight_task_cancellation().is_some_and(|context| context.is_cancelled()) {
        panic::panic_any(TaskCancelledSignal);
    }
}

pub fn render_duration(nanoseconds: i128) -> String {
    let negative = nanoseconds.is_negative();
    let magnitude = nanoseconds.unsigned_abs();
    let whole_milliseconds = magnitude / NANOS_PER_MILLISECOND as u128;
    let fractional_nanoseconds = magnitude % NANOS_PER_MILLISECOND as u128;
    let sign = if negative { "-" } else { "" };

    if fractional_nanoseconds == 0 {
        return format!("{sign}{whole_milliseconds}ms");
    }

    let fractional = format!("{fractional_nanoseconds:06}");
    format!(
        "{sign}{whole_milliseconds}.{}ms",
        fractional.trim_end_matches('0')
    )
}

pub fn duration_to_milliseconds(nanoseconds: i128) -> f64 {
    exact_i128_ratio_to_f64(nanoseconds, NANOS_PER_MILLISECOND as u128)
}

pub fn duration_to_seconds(nanoseconds: i128) -> f64 {
    exact_i128_ratio_to_f64(nanoseconds, NANOS_PER_SECOND as u128)
}

fn exact_i128_ratio_to_f64(numerator: i128, denominator: u128) -> f64 {
    debug_assert!(denominator > 0);
    if numerator == 0 {
        return 0.0;
    }

    let negative = numerator.is_negative();
    let numerator = numerator.unsigned_abs();
    let numerator_log2 = 127_i32 - numerator.leading_zeros() as i32;
    let denominator_log2 = 127_i32 - denominator.leading_zeros() as i32;
    let mut exponent = numerator_log2 - denominator_log2;
    let ratio_is_below_exponent = if exponent >= 0 {
        numerator < denominator << (exponent as u32)
    } else {
        numerator << ((-exponent) as u32) < denominator
    };
    if ratio_is_below_exponent {
        exponent -= 1;
    }

    let significand_shift = 52 - exponent;
    let (scaled_numerator, scaled_denominator) = if significand_shift >= 0 {
        (numerator << (significand_shift as u32), denominator)
    } else {
        (numerator, denominator << ((-significand_shift) as u32))
    };
    let mut significand = scaled_numerator / scaled_denominator;
    let remainder = scaled_numerator % scaled_denominator;
    let twice_remainder = remainder * 2;
    if twice_remainder > scaled_denominator
        || (twice_remainder == scaled_denominator && significand & 1 == 1)
    {
        significand += 1;
    }
    if significand == 1_u128 << 53 {
        significand >>= 1;
        exponent += 1;
    }

    debug_assert!((1_u128 << 52..1_u128 << 53).contains(&significand));
    let biased_exponent = u64::try_from(exponent + 1023)
        .expect("an i128 Duration ratio always has a normal f64 exponent");
    let fraction = u64::try_from(significand - (1_u128 << 52))
        .expect("a binary64 significand always fits its fraction field");
    let sign = if negative { 1_u64 << 63 } else { 0 };
    f64::from_bits(sign | (biased_exponent << 52) | fraction)
}

pub fn duration_to_host_timer(nanoseconds: i128, label: &str) -> io::Result<StdDuration> {
    if nanoseconds < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} must be non-negative"),
        ));
    }

    let seconds = nanoseconds / NANOS_PER_SECOND;
    let seconds = u64::try_from(seconds).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} exceeds the host timer range"),
        )
    })?;
    let subsecond_nanoseconds = (nanoseconds % NANOS_PER_SECOND) as u32;
    let duration = StdDuration::new(seconds, subsecond_nanoseconds);
    checked_deadline_after(duration, label)?;
    Ok(duration)
}

fn checked_deadline_after_with<F>(
    now: Instant,
    duration: StdDuration,
    label: &str,
    checked_add: F,
) -> io::Result<Instant>
where
    F: FnOnce(Instant, StdDuration) -> Option<Instant>,
{
    checked_add(now, duration).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} exceeds the host deadline range"),
        )
    })
}

/// The deadline `duration` after `now`, or `None` when no supported host
/// can represent it.
///
/// The Linux clock counts signed 64-bit seconds and the macOS clock fewer.
/// The Windows clock counts further, so the shared limit is applied here:
/// a deadline more than `i64::MAX` seconds after the process first asked
/// is out of range on every host, never a wait that outlives the machine.
pub fn host_deadline_after(now: Instant, duration: StdDuration) -> Option<Instant> {
    static FIRST_USE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let limit = StdDuration::new(i64::MAX as u64, 0);
    let since_first_use = now.saturating_duration_since(*FIRST_USE.get_or_init(|| now));
    if since_first_use.checked_add(duration)? > limit {
        return None;
    }
    now.checked_add(duration)
}

fn checked_deadline_after(duration: StdDuration, label: &str) -> io::Result<Instant> {
    checked_deadline_after_with(Instant::now(), duration, label, host_deadline_after)
}

pub fn nominal_runtime_base_name(name: &str) -> &str {
    // The separator is one byte, so a byte search finds it without the
    // general character searcher.
    match memchr::memchr(DIRECT_RUNTIME_TYPE_SEPARATOR as u8, name.as_bytes()) {
        Some(index) => &name[..index],
        None => name,
    }
}

pub fn embedded_nominal_runtime_type_name(name: &str) -> Option<&str> {
    name.split_once(DIRECT_RUNTIME_TYPE_SEPARATOR)
        .map(|(_, runtime_type)| runtime_type)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HttpBodyFraming {
    ContentLength(usize),
    Chunked,
    UntilClose,
}

pub use crate::text::Text;

#[derive(Debug)]
pub enum Value {
    Int(IntegerValue),
    Float(f64),
    Bool(bool),
    String(crate::text::Text),
    Tuple(TupleValue),
    Vec(VecValue),
    Array(ArrayValue),
    Set(SetValue),
    Map(MapValue),
    Duration(i128),
    Rng(RngValue),
    Range(RangeValue),
    ModuleNamespace(ModuleNamespaceValue),
    Function(Arc<FunctionValue>),
    Unit,
    FfiHandle(FfiHandleValue),
    Instance(InstanceValue),
    EnumVariant(EnumVariantValue),
    Union(Box<UnionValue>),
    Channel(ChannelValue),
    Task(TaskValue),
    TaskGroup(TaskGroupValue),
    File(FileValue),
    TcpListener(TcpListenerValue),
    TcpStream(TcpStreamValue),
    UdpSocket(UdpSocketValue),
    UdpDatagram(UdpDatagramValue),
    HttpListener(HttpListenerValue),
    HttpExchange(HttpExchangeValue),
    HttpResponse(HttpResponseValue),
    Tensor(TensorValue),
    /// A `sync.Cell` or `sync.Atom`: state several tasks share.
    Sync(SyncValue),
    WebSocketListener(WebSocketListenerValue),
    WebSocket(WebSocketValue),
    ProcessChild(ProcessChildValue),
    ProcessPipe(ProcessPipeValue),
    ProcessCompleted(ProcessCompletedValue),
    ProcessSupervisor(ProcessSupervisorValue),
    UnixListener(UnixListenerValue),
    UnixStream(UnixStreamValue),
    TlsListener(TlsListenerValue),
    TlsStream(TlsStreamValue),
    /// A generator frame (Batch 9). Not Transfer and not cloneable.
    Generator(GeneratorValue),
    CollectionStore(ordered_collections::Store),
    /// A trait object of the interpreter: a value together with the type it
    /// had where it was converted. Generated code keeps the value in its own
    /// box instead and never builds this.
    TraitObject(Box<TraitObjectValue>),
}

/// The value a trait object holds and its exact type. The value alone does
/// not say it: a `float32` and a `float64` are the same `Value`, and so are
/// a `Maybe[int32].Nothing` and a `Maybe[int64].Nothing`.
#[derive(Clone, Debug)]
pub struct TraitObjectValue {
    pub held: Arc<Type>,
    pub value: Value,
}

impl Value {
    /// A `str` value holding `text`.
    pub fn string(text: impl Into<crate::text::Text>) -> Value {
        Value::String(text.into())
    }
}

/// Interpreter and opaque boundary transport for a selected union payload.
/// Native local layout is planned independently by the shared MIR layout plan.
/// Allocation counters for the representation phase (checkpoint Q9 A, Q15 A,
/// Q16 A). Both runtimes count every union payload box, closure environment,
/// opaque runtime box, and callable overflow allocation, and a process whose
/// `AURA_RUNTIME_STATS` environment variable is `1` reports the totals on
/// standard error when its program ends, so measurements are the same
/// numbers on the interpreter and the direct backend. The direct runtime also
/// counts the retains, releases, and copies of its boxes, and the boxes it
/// frees. Every counter runs only when the report is requested, so a
/// retain or an allocation costs one relaxed load otherwise. The interpreter reports zero for
/// them.
pub mod representation_stats {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::OnceLock;

    static UNION_PAYLOAD_BOXES: AtomicU64 = AtomicU64::new(0);
    static CLOSURE_ENVIRONMENTS: AtomicU64 = AtomicU64::new(0);
    static OPAQUE_BOXES: AtomicU64 = AtomicU64::new(0);
    static CALLABLE_OVERFLOW_ALLOCATIONS: AtomicU64 = AtomicU64::new(0);
    static CLONED_ELEMENTS: AtomicU64 = AtomicU64::new(0);
    static RETAINS: AtomicU64 = AtomicU64::new(0);
    static RELEASES: AtomicU64 = AtomicU64::new(0);
    static CLONES: AtomicU64 = AtomicU64::new(0);
    static FREED_BOXES: AtomicU64 = AtomicU64::new(0);
    static CONVERSIONS: AtomicU64 = AtomicU64::new(0);

    /// Whether the ownership counters count. The direct runtime turns them on
    /// at startup when the report is requested.
    static OWNERSHIP_COUNTING: AtomicBool = AtomicBool::new(false);

    /// The environment variable that requests the exit report.
    pub const ENV_VAR: &str = "AURA_RUNTIME_STATS";

    /// A snapshot of the process-wide counters.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct RepresentationStats {
        pub union_payload_boxes: u64,
        pub closure_environments: u64,
        pub opaque_boxes: u64,
        pub callable_overflow_allocations: u64,
        /// List elements, set members, dictionary entries, instance fields,
        /// and JSON array or object members copied by deep clones. It grows
        /// with the size of what is cloned, so a hidden clone of a whole
        /// collection shows up in proportion to that collection.
        pub cloned_elements: u64,
        /// Direct-runtime retains of a box: one more reference to it.
        pub retains: u64,
        /// Direct-runtime releases of a box reference.
        pub releases: u64,
        /// Direct-runtime copies of a box's value: explicit clones, and a
        /// consuming helper that copies a box another reference still holds.
        pub clones: u64,
        /// Direct-runtime boxes freed. A program that ends with every box
        /// it allocated freed reports as many as `opaque_boxes`.
        pub freed_boxes: u64,
        /// Values the direct runtime built from a class, enum, tuple, or
        /// record's bytes in a typed layout, or wrote into such bytes.
        pub conversions: u64,
    }

    impl RepresentationStats {
        /// The counters that grew since `earlier`.
        pub fn since(self, earlier: RepresentationStats) -> RepresentationStats {
            RepresentationStats {
                union_payload_boxes: self.union_payload_boxes - earlier.union_payload_boxes,
                closure_environments: self.closure_environments - earlier.closure_environments,
                opaque_boxes: self.opaque_boxes - earlier.opaque_boxes,
                callable_overflow_allocations: self.callable_overflow_allocations
                    - earlier.callable_overflow_allocations,
                cloned_elements: self.cloned_elements - earlier.cloned_elements,
                retains: self.retains - earlier.retains,
                releases: self.releases - earlier.releases,
                clones: self.clones - earlier.clones,
                freed_boxes: self.freed_boxes - earlier.freed_boxes,
                conversions: self.conversions - earlier.conversions,
            }
        }

        /// The report line a backend prints at exit.
        pub fn report_line(self, backend: &str) -> String {
            format!(
                "aura runtime stats ({backend}): union_payload_boxes={} closure_environments={} opaque_boxes={} callable_overflow_allocations={} cloned_elements={} retains={} releases={} clones={} freed_boxes={} conversions={}",
                self.union_payload_boxes,
                self.closure_environments,
                self.opaque_boxes,
                self.callable_overflow_allocations,
                self.cloned_elements,
                self.retains,
                self.releases,
                self.clones,
                self.freed_boxes,
                self.conversions
            )
        }

        /// Parses a report line back into counters.
        pub fn parse_report_line(line: &str) -> Option<(String, RepresentationStats)> {
            let rest = line.strip_prefix("aura runtime stats (")?;
            let (backend, fields) = rest.split_once("): ")?;
            let mut stats = RepresentationStats::default();
            for field in fields.split_whitespace() {
                let (name, value) = field.split_once('=')?;
                let value = value.parse::<u64>().ok()?;
                match name {
                    "union_payload_boxes" => stats.union_payload_boxes = value,
                    "closure_environments" => stats.closure_environments = value,
                    "opaque_boxes" => stats.opaque_boxes = value,
                    "callable_overflow_allocations" => stats.callable_overflow_allocations = value,
                    "cloned_elements" => stats.cloned_elements = value,
                    "retains" => stats.retains = value,
                    "releases" => stats.releases = value,
                    "clones" => stats.clones = value,
                    "freed_boxes" => stats.freed_boxes = value,
                    "conversions" => stats.conversions = value,
                    _ => return None,
                }
            }
            Some((backend.to_string(), stats))
        }
    }

    /// Whether the allocation counters count: only when the process asked
    /// for the report, which it reads once. Each count is an atomic add on
    /// a word every thread shares, so counting unasked would cost each box
    /// a locked instruction and, across workers, a contended cache line.
    /// Unit tests always count.
    #[inline]
    fn counting() -> bool {
        if cfg!(test) {
            return true;
        }
        static REQUESTED: OnceLock<bool> = OnceLock::new();
        *REQUESTED.get_or_init(requested)
    }

    #[inline]
    fn note_allocation(counter: &AtomicU64, count: u64) {
        if counting() {
            counter.fetch_add(count, Ordering::Relaxed);
        }
    }

    pub fn note_union_payload_box() {
        note_allocation(&UNION_PAYLOAD_BOXES, 1);
    }

    pub fn note_closure_environment() {
        note_allocation(&CLOSURE_ENVIRONMENTS, 1);
    }

    pub fn note_opaque_box() {
        note_allocation(&OPAQUE_BOXES, 1);
    }

    pub fn note_callable_overflow_allocation() {
        note_allocation(&CALLABLE_OVERFLOW_ALLOCATIONS, 1);
    }

    pub fn note_cloned_elements(count: usize) {
        if count > 0 {
            note_allocation(&CLONED_ELEMENTS, count as u64);
        }
    }

    /// Turns the ownership counters on when the process asked for the
    /// report. The direct runtime calls it once when a program starts.
    pub fn start_ownership_counting_if_requested() {
        OWNERSHIP_COUNTING.fetch_or(requested(), Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn set_ownership_counting(on: bool) {
        OWNERSHIP_COUNTING.store(on, Ordering::Relaxed);
    }

    /// Whether the ownership counters count, so every retain and release
    /// must reach the runtime.
    #[inline]
    pub fn ownership_counting() -> bool {
        OWNERSHIP_COUNTING.load(Ordering::Relaxed)
    }

    #[inline]
    fn note_ownership(counter: &AtomicU64) {
        if OWNERSHIP_COUNTING.load(Ordering::Relaxed) {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn note_retain() {
        note_ownership(&RETAINS);
    }

    pub fn note_release() {
        note_ownership(&RELEASES);
    }

    pub fn note_clone() {
        note_ownership(&CLONES);
    }

    pub fn note_box_freed() {
        note_ownership(&FREED_BOXES);
    }

    pub fn note_conversion() {
        note_ownership(&CONVERSIONS);
    }

    /// The current totals.
    pub fn snapshot() -> RepresentationStats {
        RepresentationStats {
            union_payload_boxes: UNION_PAYLOAD_BOXES.load(Ordering::Relaxed),
            closure_environments: CLOSURE_ENVIRONMENTS.load(Ordering::Relaxed),
            opaque_boxes: OPAQUE_BOXES.load(Ordering::Relaxed),
            callable_overflow_allocations: CALLABLE_OVERFLOW_ALLOCATIONS.load(Ordering::Relaxed),
            cloned_elements: CLONED_ELEMENTS.load(Ordering::Relaxed),
            retains: RETAINS.load(Ordering::Relaxed),
            releases: RELEASES.load(Ordering::Relaxed),
            clones: CLONES.load(Ordering::Relaxed),
            freed_boxes: FREED_BOXES.load(Ordering::Relaxed),
            conversions: CONVERSIONS.load(Ordering::Relaxed),
        }
    }

    /// Whether the process asked for the exit report.
    pub fn requested() -> bool {
        std::env::var_os(ENV_VAR).is_some_and(|value| value == "1")
    }

    /// Prints the report on standard error when requested.
    pub fn report_if_requested(backend: &str) {
        if requested() {
            eprintln!("{}", snapshot().report_line(backend));
        }
    }
}

/// Boxes a union value and counts the allocation for the representation
/// measurements; every runtime union construction goes through here.
pub fn union_value(union_type: Type, member_index: usize, payload: Value) -> Value {
    shared_union_value(Arc::new(union_type), member_index, payload)
}

/// A union value whose type other values share, so building and dropping
/// it neither copies nor frees the type.
pub fn shared_union_value(
    union_type: Arc<Type>,
    member_index: usize,
    payload: impl Into<UnionPayload>,
) -> Value {
    representation_stats::note_union_payload_box();
    Value::Union(Box::new(UnionValue {
        union_type,
        member_index,
        payload: payload.into(),
    }))
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnionValue {
    pub union_type: Arc<Type>,
    pub member_index: usize,
    pub payload: UnionPayload,
}

/// A non-null foreign-owned opaque address tagged with its Aura nominal
/// type.
///
/// The address is deliberately stored as an integer rather than a raw
/// pointer so the general runtime value remains `Send`. Cloning this internal
/// transport value aliases the same foreign object; Aura's semantic move and
/// Transfer rules still prevent source programs from cloning or task-sending
/// an opaque handle.
///
/// The clones share one core. When the handle's type declares a `drop`
/// function, the core calls it once, when its last clone goes away, unless
/// the handle was given up first with [`FfiHandleValue::give_up`].
#[derive(Clone)]
pub struct FfiHandleValue {
    type_name: String,
    core: Arc<FfiHandleCore>,
}

/// The C function that releases the foreign object behind a handle.
pub type FfiHandleDrop = unsafe extern "C" fn(*mut c_void);

struct FfiHandleCore {
    /// The address of the foreign object, or 0 once the program gave it
    /// to a foreign function that takes it as `own`.
    address: AtomicUsize,
    drop: Option<FfiHandleDrop>,
}

impl Drop for FfiHandleCore {
    fn drop(&mut self) {
        let address = *self.address.get_mut();
        if let (Some(release), true) = (self.drop, address != 0) {
            // SAFETY: the declaration of the handle's type names this
            // function as the one that releases an object of the type,
            // and the program still owns the object at `address`.
            unsafe { release(address as *mut c_void) };
        }
    }
}

impl fmt::Debug for FfiHandleValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FfiHandleValue")
            .field("type_name", &self.type_name)
            .field("pointer", &"<opaque>")
            .finish()
    }
}

impl FfiHandleValue {
    pub fn new(type_name: String, pointer: *mut c_void) -> Option<Self> {
        Self::owned(type_name, pointer, None)
    }

    /// A handle for the non-null `pointer` that calls `drop` on it when the
    /// program lets go of the handle without giving it to a foreign
    /// function.
    pub fn owned(
        type_name: String,
        pointer: *mut c_void,
        drop: Option<FfiHandleDrop>,
    ) -> Option<Self> {
        NonZeroUsize::new(pointer as usize).map(|address| Self {
            type_name,
            core: Arc::new(FfiHandleCore {
                address: AtomicUsize::new(address.get()),
                drop,
            }),
        })
    }

    /// Ends the program's ownership of the foreign object and returns its
    /// previous address, or null if ownership had already ended.
    pub fn take_ptr(&self) -> *mut c_void {
        self.core.address.swap(0, Ordering::AcqRel) as *mut c_void
    }

    /// Ends the program's ownership of the foreign object: a foreign
    /// function took it, or stored another one over it. The `drop`
    /// function does not run for it.
    pub fn give_up(&self) {
        let _ = self.take_ptr();
    }

    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    pub fn as_ptr(&self) -> *mut c_void {
        self.core.address.load(Ordering::Acquire) as *mut c_void
    }
}

/// A capture-free Aura function value.
///
/// MIR execution resolves `name` through its function table. Native execution
/// additionally carries the uniform boxed-argument thunk address used for
/// indirect calls and task starts. The source metadata keeps task ancestry
/// diagnostics as precise for calls through stored values as for direct names.
#[derive(Debug)]
pub struct FunctionValue {
    pub name: String,
    pub signature: Type,
    pub source_path: Option<String>,
    pub entry_span: Span,
    pub direct_thunk: Option<i64>,
    pub direct_default_binder: Option<i64>,
    /// Present only for capturing lambdas. Clones share this state so the
    /// interpreter's internal value snapshots cannot accidentally duplicate a
    /// single-use closure environment.
    pub closure_environment: Option<Arc<ClosureEnvironment>>,
    /// The inline callable that compiled code boxed into this value.
    /// Compiled code that reads the value back calls through it directly.
    pub direct_callable: Option<Arc<DirectCallable>>,
}

impl Clone for FunctionValue {
    fn clone(&self) -> Self {
        let direct_callable = match self.direct_callable.as_ref() {
            Some(callable) if callable.is_mutable() => {
                // Mutable inline words are updated without locking, so clones
                // settle the state into the synchronized closure environment
                // and drop the shared DirectCallable handle.
                if let Some(env) = &self.closure_environment {
                    env.settle();
                } else {
                    callable.release();
                }
                None
            }
            other => other.cloned(),
        };
        Self {
            name: self.name.clone(),
            signature: self.signature.clone(),
            source_path: self.source_path.clone(),
            entry_span: self.entry_span,
            direct_thunk: self.direct_thunk,
            direct_default_binder: self.direct_default_binder,
            closure_environment: self.closure_environment.clone(),
            direct_callable,
        }
    }
}

/// An inline callable of compiled code kept inside a boxed function value:
/// the descriptor word and three environment words, as compiled code holds
/// them in a local. A compiled caller that reads the boxed value back calls
/// the descriptor's `invoke` on these words, so the call costs what a call
/// through a local costs.
///
/// The words own their captures. A Shared closure never changes them, so
/// the boxed captures of the runtime, made on first use, stay equal to
/// them. A Mutable closure changes them on each call. Its boxed captures
/// are made from the words when runtime code first needs them, and the
/// words are released then, so one of the two holds the state at a time.
// Generated code reads the ABI key and release flag before calling through
// the environment. Keep this layout stable across compiler and runtime builds.
#[repr(C)]
pub struct DirectCallable {
    words: std::cell::UnsafeCell<[i64; 4]>,
    abi_key: i64,
    capture_count: usize,
    boxed_captures: fn(&DirectCallable) -> Vec<ClosureCaptureValue>,
    mutable: bool,
    released: AtomicBool,
}

// SAFETY: the words are read and written only by the one owner of the
// boxed value, as the captures of any closure are. A closure crosses a task
// boundary only when every capture is Transfer.
unsafe impl Send for DirectCallable {}
unsafe impl Sync for DirectCallable {}

impl fmt::Debug for DirectCallable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DirectCallable")
            .field("capture_count", &self.capture_count)
            .field("mutable", &self.mutable)
            .finish_non_exhaustive()
    }
}

impl DirectCallable {
    /// Offsets used by generated code while a boxed value owns the callable.
    /// The runtime checks them in the direct list-layout fingerprint.
    pub const WORDS_OFFSET: i32 = std::mem::offset_of!(Self, words) as i32;
    pub const ABI_KEY_OFFSET: i32 = std::mem::offset_of!(Self, abi_key) as i32;
    pub const RELEASED_OFFSET: i32 = std::mem::offset_of!(Self, released) as i32;

    /// The offset of the `drop` adapter in a callable descriptor.
    pub const DESCRIPTOR_DROP: usize = 8;
    /// The offset of the `retain` adapter in a callable descriptor.
    pub const DESCRIPTOR_RETAIN: usize = 16;
    /// The offset of the adapter that boxes the words with their captures.
    pub const DESCRIPTOR_BOX_CAPTURES: usize = 48;

    /// Takes over `words`, which own their captures.
    ///
    /// # Safety
    ///
    /// `words[0]` is the address of a callable descriptor of compiled code
    /// and the other words are an environment that descriptor describes.
    pub unsafe fn new(
        words: [i64; 4],
        abi_key: i64,
        mutable: bool,
        capture_count: usize,
        boxed_captures: fn(&DirectCallable) -> Vec<ClosureCaptureValue>,
    ) -> Self {
        Self {
            words: std::cell::UnsafeCell::new(words),
            abi_key,
            mutable,
            capture_count,
            released: AtomicBool::new(false),
            boxed_captures,
        }
    }

    /// The address of the words, for a compiled caller whose contract has
    /// the key `abi_key`, or `None` when the words were released or belong
    /// to another contract.
    pub fn words_for(&self, abi_key: i64) -> Option<*mut i64> {
        (self.abi_key == abi_key && !self.released.load(Ordering::Acquire))
            .then(|| self.words.get().cast::<i64>())
    }

    /// Copies the words of a Shared callable to `dst` with a reference of
    /// their own to each capture, for a compiled caller whose contract has
    /// the key `abi_key`. A Mutable callable keeps its state in one place
    /// and is not copied.
    ///
    /// # Safety
    ///
    /// `dst` is four writable words.
    pub unsafe fn copy_shared_into(&self, abi_key: i64, dst: *mut i64) -> bool {
        if self.mutable {
            return false;
        }
        let Some(words) = self.words_for(abi_key) else {
            return false;
        };
        // SAFETY: `new` received a descriptor of compiled code, whose word
        // at `DESCRIPTOR_RETAIN` is its `retain(callable_ptr)` adapter.
        unsafe {
            std::ptr::copy_nonoverlapping(words, dst, 4);
            let descriptor = *dst as *const u8;
            let retain: unsafe extern "C-unwind" fn(*mut i64) = std::mem::transmute(
                descriptor
                    .add(Self::DESCRIPTOR_RETAIN)
                    .cast::<usize>()
                    .read(),
            );
            retain(dst);
        }
        true
    }

    /// The address of the words while they are live.
    pub fn live_words(&self) -> Option<*mut i64> {
        (!self.released.load(Ordering::Acquire)).then(|| self.words.get().cast::<i64>())
    }

    pub fn capture_count(&self) -> usize {
        self.capture_count
    }

    pub fn is_mutable(&self) -> bool {
        self.mutable
    }

    /// Releases the captures the words own. Later calls do nothing.
    pub fn release(&self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        let words = self.words.get().cast::<i64>();
        // SAFETY: `new` received a descriptor of compiled code, whose word
        // at `DESCRIPTOR_DROP` is its `drop(callable_ptr)` adapter.
        unsafe {
            let descriptor = *words as *const u8;
            let drop_adapter: unsafe extern "C-unwind" fn(*mut i64) =
                std::mem::transmute(descriptor.add(Self::DESCRIPTOR_DROP).cast::<usize>().read());
            drop_adapter(words);
        }
    }
}

impl Drop for DirectCallable {
    fn drop(&mut self) {
        self.release();
    }
}

#[derive(Clone, Debug)]
pub struct ClosureCaptureValue {
    pub name: String,
    pub ty: Type,
    pub value: Value,
    pub source_place: Option<String>,
    pub mutable: bool,
}

#[derive(Debug)]
pub struct ClosureEnvironment {
    captures: Mutex<Option<Vec<ClosureCaptureValue>>>,
    consuming: bool,
    consumed: Mutex<bool>,
    /// The inline callable whose captures have not been boxed yet.
    pending: Mutex<Option<Arc<DirectCallable>>>,
}

/// The value captured at `path` inside the closure `callable`. Each ten bits
/// of `path`, from the lowest, hold one position counted from one, so a
/// closure captured by a closure is one position further. Compiled code reads
/// a value out of the callable a module constant holds, once.
pub fn captured_value(callable: &Value, path: i64) -> Result<Value> {
    let missing = || {
        Diagnostic::new(format!(
            "expected a closure that captured a value at {path}, found {callable:?}"
        ))
    };
    let mut rest = path;
    let mut value = callable.clone();
    while rest > 0 {
        let index = (rest as usize % 1024).checked_sub(1).ok_or_else(missing)?;
        rest /= 1024;
        value = match &value {
            Value::Function(function) => function
                .closure_environment
                .as_ref()
                .and_then(|environment| environment.captured(index)),
            _ => None,
        }
        .ok_or_else(missing)?;
    }
    Ok(value)
}

impl ClosureEnvironment {
    /// The number of captured values the environment was created with.
    pub fn capture_count(&self) -> usize {
        if let Some(pending) = self
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
        {
            return pending.capture_count();
        }
        self.captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map_or(0, Vec::len)
    }

    /// Whether any captured value satisfies `predicate`.
    pub fn any_capture(&self, predicate: impl Fn(&Value) -> bool) -> bool {
        self.captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|captures| captures.iter().any(|capture| predicate(&capture.value)))
    }

    /// A new reference to the captured value at `index`.
    pub fn captured(&self, index: usize) -> Option<Value> {
        self.settle();
        self.captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()?
            .get(index)
            .map(|capture| capture.value.clone())
    }

    /// Consumes this environment when uniquely owned and returns its captured values.
    pub fn into_captured_values(self: Arc<Self>) -> Vec<Value> {
        let Ok(env) = Arc::try_unwrap(self) else {
            return Vec::new();
        };
        env.captures
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .map_or_else(Vec::new, |captures| {
                captures.into_iter().map(|capture| capture.value).collect()
            })
    }

    pub fn new(captures: Vec<ClosureCaptureValue>, consuming: bool) -> Self {
        representation_stats::note_closure_environment();
        Self {
            captures: Mutex::new(Some(captures)),
            consuming,
            consumed: Mutex::new(false),
            pending: Mutex::new(None),
        }
    }

    /// The environment of a repeatable closure that compiled code boxed.
    /// Its captures stay in the inline callable until runtime code needs
    /// them as values.
    pub fn deferred(callable: Arc<DirectCallable>) -> Self {
        // The boxed captures are counted when they are made.
        Self {
            captures: Mutex::new(None),
            consuming: false,
            consumed: Mutex::new(false),
            pending: Mutex::new(Some(callable)),
        }
    }

    /// Boxes the captures of a deferred environment. A Mutable closure's
    /// state moves to the boxed captures, so its inline words are released.
    fn settle(&self) {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(callable) = pending.take() else {
            return;
        };
        let captures = (callable.boxed_captures)(&callable);
        *self
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(captures);
        if callable.is_mutable() {
            callable.release();
        }
        drop(pending);
    }

    /// Takes the captures out, leaving the environment consumed.
    pub fn take_captures(&self) -> Option<Vec<ClosureCaptureValue>> {
        self.settle();
        self.captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    pub fn arguments(&self, function_name: &str) -> Result<Vec<ClosureCaptureValue>> {
        self.settle();
        let mut captures = self
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.consuming {
            let mut consumed = self
                .consumed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *consumed {
                return Err(Diagnostic::new(format!(
                    "closure `{function_name}` has already consumed its captured environment"
                )));
            }
            *consumed = true;
            let captures = captures.as_mut().ok_or_else(|| {
                Diagnostic::new(format!(
                    "closure `{function_name}` has already consumed its captured environment"
                ))
            })?;
            return Ok(captures
                .iter_mut()
                .map(|capture| ClosureCaptureValue {
                    name: capture.name.clone(),
                    ty: capture.ty.clone(),
                    value: std::mem::replace(&mut capture.value, Value::Unit),
                    source_place: capture.source_place.clone(),
                    mutable: capture.mutable,
                })
                .collect());
        }
        let captures = captures
            .as_ref()
            .expect("repeatable closure environments remain initialized");
        let mut copied =
            try_array_buffer(captures.len(), "Array-containing closure environment copy")?;
        for capture in captures {
            copied.push(ClosureCaptureValue {
                name: capture.name.clone(),
                ty: capture.ty.clone(),
                value: try_clone_array_containing_value(&capture.value)?,
                source_place: capture.source_place.clone(),
                mutable: capture.mutable,
            });
        }
        Ok(copied)
    }

    pub fn write_back_mutable(&self, index: usize, value: Value) -> Result<()> {
        self.settle();
        let mut captures = self
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let captures = captures.as_mut().ok_or_else(|| {
            Diagnostic::new("cannot write back into a consumed closure environment")
        })?;
        let capture = captures
            .get_mut(index)
            .ok_or_else(|| Diagnostic::new(format!("closure has no capture at index {index}")))?;
        if !capture.mutable {
            return Err(Diagnostic::new(format!(
                "closure capture `{}` is not mutable",
                capture.name
            )));
        }
        capture.value = value;
        Ok(())
    }

    pub fn capture_value(&self, index: usize) -> Result<Value> {
        self.settle();
        let captures = self
            .captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let capture = captures
            .as_ref()
            .and_then(|captures| captures.get(index))
            .ok_or_else(|| {
                Diagnostic::new(format!("closure has no live capture at index {index}"))
            })?;
        try_clone_array_containing_value(&capture.value)
    }
}

impl PartialEq for FunctionValue {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.signature == other.signature
            && match (&self.closure_environment, &other.closure_environment) {
                (None, None) => true,
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                _ => false,
            }
    }
}

#[derive(Clone, Debug)]
pub struct InstanceValue {
    pub class_name: RuntimeName,
    pub fields: InstanceFields,
}

pub use crate::native_runtime::TypedFields;

/// The fields of a class instance: a map from names to values, or, for an
/// instance generated code built, one block in its class's layout (see
/// `native_class_layouts.rs`). Both read the same: [`Self::get`] borrows a
/// field the instance keeps as a value or a box and reads one it keeps
/// inline, and [`Self::iter`] visits the fields in name order.
#[derive(Clone)]
pub enum InstanceFields {
    Hooked(class_drop::HookFields),
    Map(BTreeMap<String, Value>),
    Typed(TypedFields),
    /// Recovered failure details are formatted when Aura first reads a field.
    Recovered(Arc<RecoveredTrapFields>),
}

/// An immutable snapshot of the failed call. Copies share the snapshot until
/// their first write, when they become ordinary independent field maps.
pub struct RecoveredTrapFields {
    fields: LazyLock<BTreeMap<String, Value>, TrapFieldInitializer>,
}

// Only a program that constructs a Trap needs to link its diagnostic formatter.
type TrapFieldInitializer = Box<dyn FnOnce() -> BTreeMap<String, Value> + Send + Sync>;

impl RecoveredTrapFields {
    fn map(&self) -> &BTreeMap<String, Value> {
        &self.fields
    }
}

impl Default for InstanceFields {
    fn default() -> Self {
        Self::Map(BTreeMap::new())
    }
}

impl From<BTreeMap<String, Value>> for InstanceFields {
    fn from(fields: BTreeMap<String, Value>) -> Self {
        Self::Map(fields)
    }
}

impl<const N: usize> From<[(String, Value); N]> for InstanceFields {
    fn from(fields: [(String, Value); N]) -> Self {
        Self::Map(fields.into())
    }
}

impl FromIterator<(String, Value)> for InstanceFields {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(fields: I) -> Self {
        Self::Map(fields.into_iter().collect())
    }
}

impl fmt::Debug for InstanceFields {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}

/// The fields of an instance, in name order.
pub enum InstanceFieldIter<'a> {
    Map(std::collections::btree_map::Iter<'a, String, Value>),
    Typed(Box<dyn DoubleEndedIterator<Item = (&'a str, FieldRead<'a>)> + 'a>),
}

impl<'a> Iterator for InstanceFieldIter<'a> {
    type Item = (&'a str, FieldRead<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Map(fields) => fields
                .next()
                .map(|(name, value)| (name.as_str(), FieldRead::Borrowed(value))),
            Self::Typed(fields) => fields.next(),
        }
    }
}

impl DoubleEndedIterator for InstanceFieldIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            Self::Map(fields) => fields
                .next_back()
                .map(|(name, value)| (name.as_str(), FieldRead::Borrowed(value))),
            Self::Typed(fields) => fields.next_back(),
        }
    }
}

impl InstanceFields {
    pub fn typed(&self) -> Option<&TypedFields> {
        match self {
            Self::Hooked(fields) => fields.fields.typed(),
            Self::Typed(typed) => Some(typed),
            Self::Map(_) | Self::Recovered(_) => None,
        }
    }

    /// The map of an instance that keeps one. Only an instance generated
    /// code built keeps its fields in a layout, so `aura run` reads its
    /// instances this way.
    pub fn map(&self) -> &BTreeMap<String, Value> {
        match self {
            Self::Hooked(fields) => fields.fields.map(),
            Self::Map(fields) => fields,
            Self::Recovered(details) => details.map(),
            Self::Typed(typed) => panic!(
                "instance of `{}` keeps its fields in its layout",
                typed.layout().class_name()
            ),
        }
    }

    /// The map of the instance, made from its layout first if it keeps its
    /// fields there. Generated code then reads the instance through the
    /// runtime, so only paths that are rare take it.
    pub fn map_mut(&mut self) -> &mut BTreeMap<String, Value> {
        if let Self::Recovered(details) = self {
            *self = Self::Map(details.map().clone());
        }
        if let Self::Typed(typed) = self {
            let typed = std::mem::replace(typed, TypedFields::new(typed.layout()));
            *self = Self::Map(typed.into_map());
        }
        match self {
            Self::Hooked(fields) => fields.fields.map_mut(),
            Self::Map(fields) => fields,
            Self::Typed(_) | Self::Recovered(_) => unreachable!("the layout was turned into a map"),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Hooked(fields) => fields.fields.len(),
            Self::Map(fields) => fields.len(),
            Self::Recovered(details) => details.map().len(),
            Self::Typed(typed) => typed.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains_key(&self, name: &str) -> bool {
        match self {
            Self::Hooked(fields) => fields.fields.contains_key(name),
            Self::Map(fields) => fields.contains_key(name),
            Self::Recovered(details) => details.map().contains_key(name),
            Self::Typed(typed) => typed.contains_key(name),
        }
    }

    pub fn get(&self, name: &str) -> Option<FieldRead<'_>> {
        match self {
            Self::Hooked(fields) => fields.fields.get(name),
            Self::Map(fields) => fields.get(name).map(FieldRead::Borrowed),
            Self::Recovered(details) => details.map().get(name).map(FieldRead::Borrowed),
            Self::Typed(typed) => typed.get(name),
        }
    }

    pub fn iter(&self) -> InstanceFieldIter<'_> {
        match self {
            Self::Hooked(fields) => fields.fields.iter(),
            Self::Map(fields) => InstanceFieldIter::Map(fields.iter()),
            Self::Recovered(details) => InstanceFieldIter::Map(details.map().iter()),
            Self::Typed(typed) => InstanceFieldIter::Typed(Box::new(typed.iter())),
        }
    }

    /// The names of the fields that are not moved out, in name order.
    pub fn keys(&self) -> Box<dyn DoubleEndedIterator<Item = &str> + '_> {
        match self {
            Self::Hooked(fields) => fields.fields.keys(),
            Self::Map(fields) => Box::new(fields.keys().map(String::as_str)),
            Self::Recovered(details) => Box::new(details.map().keys().map(String::as_str)),
            Self::Typed(typed) => Box::new(typed.keys()),
        }
    }

    pub fn values(&self) -> impl Iterator<Item = FieldRead<'_>> + '_ {
        self.iter().map(|(_, value)| value)
    }

    /// Sets field `name`. An instance kept in its layout refuses a name its
    /// class has no field for, and a value that does not fit the field.
    pub fn insert(&mut self, name: &str, value: Value) -> std::result::Result<(), String> {
        match self {
            Self::Hooked(fields) => fields.fields.insert(name, value),
            Self::Map(fields) => {
                match fields.get_mut(name) {
                    Some(slot) => *slot = value,
                    None => {
                        fields.insert(name.to_string(), value);
                    }
                }
                Ok(())
            }
            Self::Typed(typed) => typed.insert(name, value),
            Self::Recovered(_) => {
                self.map_mut().insert(name.to_string(), value);
                Ok(())
            }
        }
    }

    pub fn remove(&mut self, name: &str) -> Option<Value> {
        match self {
            Self::Hooked(fields) => fields.fields.remove(name),
            Self::Map(fields) => fields.remove(name),
            Self::Typed(typed) => typed.remove(name),
            Self::Recovered(_) => self.map_mut().remove(name),
        }
    }
}

#[derive(Debug)]
pub struct EnumVariantValue {
    pub enum_name: RuntimeName,
    pub variant_name: RuntimeName,
    pub payloads: VariantPayloads,
}

/// A variant whose payloads are kept as values and include another such
/// variant: copying, comparing, and dropping it walk a chain that can be as
/// long as the program made it, so they walk it with a list of their own
/// instead of the call stack.
fn nested_value_variant(value: &Value) -> Option<&EnumVariantValue> {
    match value {
        Value::EnumVariant(variant) if matches!(variant.payloads, VariantPayloads::Values(_)) => {
            Some(variant)
        }
        _ => None,
    }
}

impl Clone for EnumVariantValue {
    fn clone(&self) -> Self {
        let VariantPayloads::Values(payloads) = &self.payloads else {
            return Self {
                enum_name: self.enum_name.clone(),
                variant_name: self.variant_name.clone(),
                payloads: self.payloads.clone(),
            };
        };
        if !payloads
            .iter()
            .any(|payload| nested_value_variant(payload).is_some())
        {
            return Self {
                enum_name: self.enum_name.clone(),
                variant_name: self.variant_name.clone(),
                payloads: VariantPayloads::Values(payloads.clone()),
            };
        }
        // Each frame is a variant being copied: its source payloads, and
        // the copies made of the ones before `copied.len()`.
        struct Frame<'a> {
            source: &'a EnumVariantValue,
            payloads: &'a [Value],
            copied: Vec<Value>,
        }
        fn frame(source: &EnumVariantValue) -> Frame<'_> {
            let payloads = match &source.payloads {
                VariantPayloads::Values(payloads) => payloads.as_slice(),
                _ => unreachable!("only value payloads are walked"),
            };
            Frame {
                source,
                payloads,
                copied: Vec::with_capacity(payloads.len()),
            }
        }
        let mut frames = vec![frame(self)];
        loop {
            let top = frames.last_mut().expect("a frame is being copied");
            if let Some(next) = top.payloads.get(top.copied.len()) {
                match nested_value_variant(next) {
                    Some(variant) => frames.push(frame(variant)),
                    None => {
                        let copy = next.clone();
                        top.copied.push(copy);
                    }
                }
                continue;
            }
            let done = frames.pop().expect("a frame is being copied");
            let copy = Self {
                enum_name: done.source.enum_name.clone(),
                variant_name: done.source.variant_name.clone(),
                payloads: VariantPayloads::Values(done.copied),
            };
            match frames.last_mut() {
                Some(parent) => parent.copied.push(Value::EnumVariant(copy)),
                None => return copy,
            }
        }
    }
}

pub use crate::native_runtime::TypedPayloads;

/// The payloads of an enum variant: values, or, for a variant generated
/// code built, one block in its enum's layout (see
/// `native_enum_layouts.rs`). Both read the same: [`Self::get`] borrows a
/// payload kept as a value or a box and reads one kept inline, and
/// [`Self::iter`] visits the payloads in order.
#[derive(Clone)]
pub enum VariantPayloads {
    Values(Vec<Value>),
    Typed(TypedPayloads),
    /// A `json.Value` that lies in a parsed document's tape. Its one
    /// payload is read out of the tape as a new value each time (see
    /// [`crate::json_tape::JsonNode::payload`]), and a write makes it
    /// values first.
    Json(crate::json_tape::JsonNode),
}

impl Default for VariantPayloads {
    fn default() -> Self {
        Self::Values(Vec::new())
    }
}

/// What [`VariantPayloads::into_parts`] moves out: the payloads where the
/// variant kept them.
pub enum PayloadParts {
    Values(Vec<Value>),
    Typed(TypedPayloads),
    Json(crate::json_tape::JsonNode),
}

/// Dropping a variant drops the variants nested in its payloads one after
/// another, from a list, so a long chain such as a linked list built of
/// `indirect` variants does not drop by recursion.
impl Drop for VariantPayloads {
    // The test for a typed variant with no box inlines, so freeing one
    // costs no call; the walk for nested variants stays out of line.
    #[inline]
    fn drop(&mut self) {
        // A typed variant freed from generated code released its boxes
        // already, and one of bytes holds none: neither holds a variant.
        if matches!(self, Self::Typed(typed) if typed.holds_no_box()) {
            return;
        }
        self.drop_nested_variants();
    }
}

impl VariantPayloads {
    /// [`Drop::drop`] of payloads that may hold a variant: a variant that
    /// holds a variant in turn is walked with a list of its own instead of
    /// by recursion.
    #[inline(never)]
    fn drop_nested_variants(&mut self) {
        if !self.holds_nested_variant() {
            return;
        }
        let mut pending = Vec::new();
        self.move_nested_variants(&mut pending);
        while let Some(mut value) = pending.pop() {
            if let Value::EnumVariant(variant) = &mut value {
                variant.payloads.move_nested_variants(&mut pending);
            }
            // `value` now holds no variant of its own to walk.
            drop(value);
        }
    }
}

impl VariantPayloads {
    /// Whether a payload is a variant that holds a variant in turn. A
    /// shallower variant drops by recursion of a single step.
    fn holds_nested_variant(&self) -> bool {
        self.any_variant_payload(|variant| {
            variant
                .payloads
                .any_variant_payload(|inner| !inner.payloads.is_empty())
        })
    }

    /// Whether `test` holds for a payload that is a variant, kept as a value
    /// or in a box.
    fn any_variant_payload(&self, test: impl Fn(&EnumVariantValue) -> bool) -> bool {
        let check = |value: &Value| matches!(value, Value::EnumVariant(variant) if test(variant));
        match self {
            Self::Values(payloads) => payloads.iter().any(check),
            Self::Typed(typed) => (0..typed.len()).any(|index| {
                typed
                    .payload_box(index)
                    .is_some_and(|boxed| check(boxed.value()))
            }),
            Self::Json(_) => false,
        }
    }

    /// Moves each payload that is a variant into `pending`, leaving the
    /// unit value or an empty box in its place.
    fn move_nested_variants(&mut self, pending: &mut Vec<Value>) {
        match self {
            Self::Values(payloads) => {
                for payload in payloads.iter_mut() {
                    if matches!(payload, Value::EnumVariant(_)) {
                        pending.push(std::mem::replace(payload, Value::Unit));
                    }
                }
            }
            Self::Typed(typed) => {
                for index in 0..typed.len() {
                    let nested = typed
                        .payload_box(index)
                        .is_some_and(|boxed| matches!(boxed.value(), Value::EnumVariant(_)));
                    if nested {
                        if let Some(boxed) = typed.take_box(index) {
                            pending.push(boxed.into_value());
                        }
                    }
                }
            }
            Self::Json(_) => {}
        }
    }
}

impl From<Vec<Value>> for VariantPayloads {
    fn from(payloads: Vec<Value>) -> Self {
        Self::Values(payloads)
    }
}

impl<const N: usize> From<[Value; N]> for VariantPayloads {
    fn from(payloads: [Value; N]) -> Self {
        Self::Values(payloads.into())
    }
}

impl FromIterator<Value> for VariantPayloads {
    fn from_iter<I: IntoIterator<Item = Value>>(payloads: I) -> Self {
        Self::Values(payloads.into_iter().collect())
    }
}

impl fmt::Debug for VariantPayloads {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

impl PartialEq for VariantPayloads {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && (0..self.len()).all(|index| self.get(index) == other.get(index))
    }
}

impl VariantPayloads {
    pub fn typed(&self) -> Option<&TypedPayloads> {
        match self {
            Self::Typed(typed) => Some(typed),
            Self::Values(_) | Self::Json(_) => None,
        }
    }

    /// The tape node of a `json.Value` that lies in a parsed document.
    pub fn json(&self) -> Option<&crate::json_tape::JsonNode> {
        match self {
            Self::Json(node) => Some(node),
            _ => None,
        }
    }

    /// The payloads of a variant that keeps them as values. Only a variant
    /// generated code built keeps its payloads in a layout, so `aura run`
    /// reads its variants this way.
    pub fn values(&self) -> &[Value] {
        match self {
            Self::Values(payloads) => payloads,
            Self::Typed(typed) => panic!(
                "variant `{}` keeps its payloads in its layout",
                typed.variant_name()
            ),
            Self::Json(_) => panic!("a `json.Value` in a tape keeps its payload there"),
        }
    }

    /// The payloads as values, made from the layout first if the variant
    /// keeps them there. Generated code then reads the variant through the
    /// runtime, so only paths that are rare take it.
    pub fn values_mut(&mut self) -> &mut Vec<Value> {
        if let Self::Typed(typed) = self {
            let typed =
                std::mem::replace(typed, TypedPayloads::new(typed.layout(), typed.variant()));
            *self = Self::Values(typed.into_vec());
        }
        if let Self::Json(node) = self {
            *self = Self::Values(node.payload().into_iter().collect());
        }
        match self {
            Self::Values(payloads) => payloads,
            Self::Typed(_) | Self::Json(_) => unreachable!("the payloads were turned into values"),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Values(payloads) => payloads.len(),
            Self::Typed(typed) => typed.len(),
            Self::Json(node) => usize::from(node.tag() != crate::json_tape::JsonTag::Null),
        }
    }

    /// Whether copying the payloads walks no tree: each is a value `leaf`
    /// accepts, or is held in the layout's block, as a scalar or a plain
    /// record, and copies as bytes.
    pub fn copy_flat(&self, leaf: impl Fn(&Value) -> bool) -> bool {
        match self {
            Self::Values(payloads) => payloads.iter().all(leaf),
            Self::Typed(typed) => typed.boxed_payloads_all(leaf),
            // A copy shares the tape.
            Self::Json(_) => true,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, index: usize) -> Option<Cow<'_, Value>> {
        match self {
            Self::Values(payloads) => payloads.get(index).map(Cow::Borrowed),
            Self::Typed(typed) => typed.get(index),
            Self::Json(node) if index == 0 => node.payload().map(Cow::Owned),
            Self::Json(_) => None,
        }
    }

    /// Payload `index` of a variant that keeps its payloads as values or
    /// in a layout. A `json.Value` in a tape gives `None`: its payload is
    /// read through the tape, and this path links none of that code.
    pub fn stored(&self, index: usize) -> Option<Cow<'_, Value>> {
        match self {
            Self::Values(payloads) => payloads.get(index).map(Cow::Borrowed),
            Self::Typed(typed) => typed.get(index),
            Self::Json(_) => None,
        }
    }

    /// Payload `index` where it lies: a payload kept as a value or in a
    /// box of its own. A scalar kept in a layout's block has no `Value` to
    /// borrow and gives `None`.
    pub fn borrowed(&self, index: usize) -> Option<&Value> {
        match self.get(index)? {
            Cow::Borrowed(payload) => Some(payload),
            Cow::Owned(_) => None,
        }
    }

    pub fn iter(&self) -> VariantPayloadIter<'_> {
        VariantPayloadIter {
            payloads: self,
            front: 0,
            back: self.len(),
        }
    }

    /// Moves payload `index` out, leaving the unit value in its place.
    pub fn take(&mut self, index: usize) -> Option<Value> {
        match self {
            Self::Values(payloads) => payloads
                .get_mut(index)
                .map(|payload| std::mem::replace(payload, Value::Unit)),
            Self::Typed(typed) => typed.take(index),
            Self::Json(_) => self
                .values_mut()
                .get_mut(index)
                .map(|payload| std::mem::replace(payload, Value::Unit)),
        }
    }

    /// Moves the box that holds payload `index` out of a typed variant,
    /// leaving its place moved out. `None` when the variant keeps its
    /// payloads as values or holds this one in place.
    pub fn take_box(&mut self, index: usize) -> Option<crate::native_runtime::ElementBox> {
        match self {
            Self::Values(_) | Self::Json(_) => None,
            Self::Typed(typed) => typed.take_box(index),
        }
    }

    pub fn into_vec(self) -> Vec<Value> {
        match self.into_parts() {
            PayloadParts::Values(payloads) => payloads,
            PayloadParts::Typed(typed) => typed.into_vec(),
            PayloadParts::Json(node) => node.payload().into_iter().collect(),
        }
    }

    /// The payloads as what they are kept in, moved out of the variant.
    pub fn into_parts(self) -> PayloadParts {
        let this = std::mem::ManuallyDrop::new(self);
        // SAFETY: `this` is never dropped or used again, so each field is
        // read out exactly once and owned by the result.
        unsafe {
            match &*this {
                Self::Values(payloads) => PayloadParts::Values(std::ptr::read(payloads)),
                Self::Typed(typed) => PayloadParts::Typed(std::ptr::read(typed)),
                Self::Json(node) => PayloadParts::Json(std::ptr::read(node)),
            }
        }
    }
}

/// Payload `index` of a variant that keeps its payloads as values, as
/// [`VariantPayloads::values`] reads them.
impl std::ops::Index<usize> for VariantPayloads {
    type Output = Value;

    fn index(&self, index: usize) -> &Value {
        &self.values()[index]
    }
}

/// Payload `index`, the payloads made values first, as
/// [`VariantPayloads::values_mut`] makes them.
impl std::ops::IndexMut<usize> for VariantPayloads {
    fn index_mut(&mut self, index: usize) -> &mut Value {
        &mut self.values_mut()[index]
    }
}

/// The payloads of a variant, in order, read one at a time by index.
pub struct VariantPayloadIter<'a> {
    payloads: &'a VariantPayloads,
    front: usize,
    back: usize,
}

impl<'a> Iterator for VariantPayloadIter<'a> {
    type Item = Cow<'a, Value>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.front == self.back {
            return None;
        }
        self.front += 1;
        self.payloads.get(self.front - 1)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.back - self.front;
        (len, Some(len))
    }
}

impl ExactSizeIterator for VariantPayloadIter<'_> {}

impl DoubleEndedIterator for VariantPayloadIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front == self.back {
            return None;
        }
        self.back -= 1;
        self.payloads.get(self.back)
    }
}

/// An enum or variant name. A copy of a value shares its names' text
/// instead of copying it, and a name the runtime spells in its own source
/// is never allocated.
///
/// A name is one word, so a variant that carries two stays small. A static
/// name keeps its address in the low 48 bits, its length in the next 15,
/// and sets the top bit. A shared name is the address of an `Arc<String>`,
/// whose top bit is clear.
pub struct RuntimeName(std::num::NonZeroUsize);

const _: () = assert!(std::mem::size_of::<usize>() == 8);

const RUNTIME_NAME_STATIC: usize = 1 << 63;
const RUNTIME_NAME_LEN_SHIFT: u32 = 48;
const RUNTIME_NAME_MAX_LEN: usize = (1 << 15) - 1;
const RUNTIME_NAME_ADDRESS: usize = (1 << RUNTIME_NAME_LEN_SHIFT) - 1;

// SAFETY: a name is either static text or an `Arc<String>`, both of which
// may move to and be shared by other threads.
unsafe impl Send for RuntimeName {}
// SAFETY: as above.
unsafe impl Sync for RuntimeName {}

impl RuntimeName {
    /// The name `name`, which shares the text. Text whose address or
    /// length does not fit the word is copied once instead. The word is a
    /// few instructions where the name is made, as a value of a parsed
    /// document names its enum and variant for every node.
    #[inline]
    pub fn from_static(name: &'static str) -> Self {
        let address = name.as_ptr() as usize;
        if address <= RUNTIME_NAME_ADDRESS && name.len() <= RUNTIME_NAME_MAX_LEN && address != 0 {
            let word = RUNTIME_NAME_STATIC | (name.len() << RUNTIME_NAME_LEN_SHIFT) | address;
            // SAFETY: the top bit is set.
            return Self(unsafe { std::num::NonZeroUsize::new_unchecked(word) });
        }
        Self::copied(name)
    }

    /// [`Self::from_static`] of text that does not fit the word.
    #[cold]
    #[inline(never)]
    fn copied(name: &str) -> Self {
        Self::shared(name.to_owned())
    }

    fn shared(name: String) -> Self {
        let word = Arc::into_raw(Arc::new(name)) as usize;
        debug_assert_eq!(word & RUNTIME_NAME_STATIC, 0);
        // SAFETY: an `Arc` is never null.
        Self(unsafe { std::num::NonZeroUsize::new_unchecked(word) })
    }

    /// Whether `other` is this very name (the same text at the same
    /// place), which is cheaper than comparing the text.
    #[inline]
    pub fn is_same(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    #[inline]
    pub(crate) fn is_static(&self) -> bool {
        self.0.get() & RUNTIME_NAME_STATIC != 0
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        let word = self.0.get();
        if self.is_static() {
            let len = (word & !RUNTIME_NAME_STATIC) >> RUNTIME_NAME_LEN_SHIFT;
            // SAFETY: the word was made from static text of this address
            // and length.
            unsafe {
                std::str::from_utf8_unchecked(std::slice::from_raw_parts(
                    (word & RUNTIME_NAME_ADDRESS) as *const u8,
                    len,
                ))
            }
        } else {
            // SAFETY: the word is the address of an `Arc<String>` this name
            // holds a count of.
            unsafe { (*(word as *const String)).as_str() }
        }
    }
}

impl Clone for RuntimeName {
    #[inline]
    fn clone(&self) -> Self {
        if !self.is_static() {
            // SAFETY: the name holds a count of the `Arc`, so it is live.
            unsafe { Arc::increment_strong_count(self.0.get() as *const String) };
        }
        Self(self.0)
    }
}

impl Drop for RuntimeName {
    #[inline]
    fn drop(&mut self) {
        if !self.is_static() {
            // SAFETY: the name gives up the count it holds.
            unsafe { drop(Arc::from_raw(self.0.get() as *const String)) };
        }
    }
}

impl Default for RuntimeName {
    fn default() -> Self {
        Self::from_static("")
    }
}

impl std::ops::Deref for RuntimeName {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl std::borrow::Borrow<str> for RuntimeName {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for RuntimeName {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for RuntimeName {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for RuntimeName {}

impl PartialOrd for RuntimeName {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RuntimeName {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl std::hash::Hash for RuntimeName {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl From<&str> for RuntimeName {
    fn from(name: &str) -> Self {
        Self::shared(name.to_owned())
    }
}

impl From<String> for RuntimeName {
    fn from(name: String) -> Self {
        Self::shared(name)
    }
}

impl From<&String> for RuntimeName {
    fn from(name: &String) -> Self {
        Self::from(name.as_str())
    }
}

impl From<RuntimeName> for String {
    fn from(name: RuntimeName) -> Self {
        name.as_str().to_string()
    }
}

impl From<&RuntimeName> for String {
    fn from(name: &RuntimeName) -> Self {
        name.as_str().to_string()
    }
}

impl fmt::Display for RuntimeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl fmt::Debug for RuntimeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl PartialEq<str> for RuntimeName {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for RuntimeName {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for RuntimeName {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<RuntimeName> for str {
    fn eq(&self, other: &RuntimeName) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<RuntimeName> for &str {
    fn eq(&self, other: &RuntimeName) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<RuntimeName> for String {
    fn eq(&self, other: &RuntimeName) -> bool {
        self.as_str() == other.as_str()
    }
}

/// The note a trap carries when a manager's `__exit__` also returned
/// `Result.Err` while the frame was failing (checkpoint F5). Both runtimes
/// render it identically so backend diagnostics stay byte-equal.
pub fn manager_exit_failure_note(class_name: &str, failure: &EnumVariantValue) -> String {
    let rendered = match failure.payloads.len() {
        1 => failure
            .payloads
            .get(0)
            .map(|payload| payload.render())
            .unwrap_or_default(),
        _ => String::new(),
    };
    format!("`{class_name}.__exit__` also failed during cleanup: {rendered}")
}

impl EnumVariantValue {
    /// The one payload of a variant that keeps its payloads as values.
    pub fn single_payload(&self) -> Option<&Value> {
        match self.payloads.values() {
            [payload] => Some(payload),
            _ => None,
        }
    }
}

/// The values of a standard `Deque`, front to back. It keeps its front values
/// in reverse order in one list and the rest in another, so equal queues may
/// be split at different places. Equality and hashing read them through this.
pub(crate) struct QueueValues<'a> {
    front: FieldRead<'a>,
    back: FieldRead<'a>,
}

impl<'a> QueueValues<'a> {
    pub(crate) fn of(instance: &'a InstanceValue) -> Option<Self> {
        if nominal_runtime_base_name(&instance.class_name) != "collections.Deque" {
            return None;
        }
        let half = |name: &str| {
            let list = instance.fields.get(name)?;
            matches!(*list, Value::Vec(_)).then_some(list)
        };
        Some(Self {
            front: half("left")?,
            back: half("right")?,
        })
    }

    fn halves(&self) -> (&ListElements, &ListElements) {
        let (Value::Vec(front), Value::Vec(back)) = (&*self.front, &*self.back) else {
            unreachable!("both halves are lists")
        };
        (&front.elements, &back.elements)
    }

    pub(crate) fn len(&self) -> usize {
        let (front, back) = self.halves();
        front.len() + back.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Cow<'_, Value>> {
        let (front, back) = self.halves();
        (0..front.len())
            .rev()
            .map(|index| front.at(index))
            .chain((0..back.len()).map(|index| back.at(index)))
    }
}

impl PartialEq for InstanceValue {
    fn eq(&self, other: &Self) -> bool {
        // Two instances of one layout made of scalars are compared as words.
        if let (Some(left), Some(right)) = (self.fields.typed(), other.fields.typed()) {
            if std::ptr::eq(left.layout(), right.layout()) {
                if let Some(plan) = left.layout().key_plan() {
                    // SAFETY: an instance's block holds its layout.
                    return unsafe { plan.words(left.data()).equals(&plan.words(right.data())) };
                }
            }
        }
        if nominal_runtime_base_name(&self.class_name)
            != nominal_runtime_base_name(&other.class_name)
        {
            return false;
        }
        if let (Some(left), Some(right)) = (QueueValues::of(self), QueueValues::of(other)) {
            return left.len() == right.len() && left.iter().eq(right.iter());
        }
        self.fields
            .iter()
            .filter(|(name, _)| *name != DIRECT_RUNTIME_TYPE_FIELD)
            .eq(other
                .fields
                .iter()
                .filter(|(name, _)| *name != DIRECT_RUNTIME_TYPE_FIELD))
    }
}

impl PartialEq for EnumVariantValue {
    fn eq(&self, other: &Self) -> bool {
        if self.payloads.is_empty() && other.payloads.is_empty() {
            return self.variant_name == other.variant_name
                && nominal_runtime_base_name(&self.enum_name)
                    == nominal_runtime_base_name(&other.enum_name);
        }
        let mut pending = vec![(self, other)];
        while let Some((left, right)) = pending.pop() {
            if nominal_runtime_base_name(&left.enum_name)
                != nominal_runtime_base_name(&right.enum_name)
                || left.variant_name != right.variant_name
                || left.payloads.len() != right.payloads.len()
            {
                return false;
            }
            for index in 0..left.payloads.len() {
                match (left.payloads.get(index), right.payloads.get(index)) {
                    (
                        Some(Cow::Borrowed(Value::EnumVariant(a))),
                        Some(Cow::Borrowed(Value::EnumVariant(b))),
                    ) => pending.push((a, b)),
                    (a, b) if a != b => return false,
                    _ => {}
                }
            }
        }
        true
    }
}

#[derive(Clone)]
pub struct VecValue {
    pub element_type: SharedType,
    pub elements: ListElements,
    /// Native lookup data for strings, callables and borrowed elements.
    /// Cloning a list starts its lookup cache empty.
    pub str_view: crate::list_elements::StrViewCache,
}

impl VecValue {
    pub fn new(element_type: Type, elements: ListElements) -> Self {
        Self {
            element_type: SharedType::from(element_type),
            elements,
            str_view: Default::default(),
        }
    }

    /// Whether the elements are `float32`s, which render with `float32`
    /// digits.
    pub fn holds_float32(&self) -> bool {
        matches!(self.elements, ListElements::Float32(_))
            || matches!(&*self.element_type, Type::Named(name, args) if args.is_empty() && name == "float32")
    }
}

impl fmt::Debug for VecValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VecValue")
            .field("element_type", &self.element_type)
            .field("elements", &self.elements)
            .finish()
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(i64)]
pub enum ArrayDType {
    Int32 = 0,
    Int64 = 1,
    Float32 = 2,
    Float64 = 3,
    /// A mask: the result of a comparison (ADR-0089).
    Bool = 4,
}

impl ArrayDType {
    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Int32),
            1 => Some(Self::Int64),
            2 => Some(Self::Float32),
            3 => Some(Self::Float64),
            4 => Some(Self::Bool),
            _ => None,
        }
    }

    pub const fn runtime_type_name(self) -> &'static str {
        match self {
            Self::Int32 => "int32",
            Self::Int64 => "int64",
            Self::Float32 => "float32",
            Self::Float64 => "float64",
            Self::Bool => "bool",
        }
    }

    /// Whether the dtype has arithmetic: every dtype but a mask.
    pub const fn is_numeric(self) -> bool {
        !matches!(self, Self::Bool)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArrayStorage {
    Int32(ArrayBuf<i32>),
    Int64(ArrayBuf<i64>),
    Float32(ArrayBuf<f32>),
    Float64(ArrayBuf<f64>),
    Bool(ArrayBuf<bool>),
}

impl PartialEq<ArrayStorage> for &ArrayStorage {
    fn eq(&self, other: &ArrayStorage) -> bool {
        **self == *other
    }
}

impl ArrayStorage {
    pub const fn dtype(&self) -> ArrayDType {
        match self {
            Self::Int32(_) => ArrayDType::Int32,
            Self::Int64(_) => ArrayDType::Int64,
            Self::Float32(_) => ArrayDType::Float32,
            Self::Float64(_) => ArrayDType::Float64,
            Self::Bool(_) => ArrayDType::Bool,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Int32(values) => values.len(),
            Self::Int64(values) => values.len(),
            Self::Float32(values) => values.len(),
            Self::Float64(values) => values.len(),
            Self::Bool(values) => values.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A numeric Array: a shape over shared element storage (ADR-0088).
///
/// `base` is a window of a buffer that other Arrays may share. Without
/// `strided`, the window holds exactly this Array's elements in row-major
/// order. With it, the Array is a view whose elements lie in the window
/// where the strides put them. Cloning shares the buffer, and every write
/// goes through [`ArrayValue::elements_mut`], which first gives the Array
/// a row-major buffer of its own.
#[derive(Clone, Debug)]
pub struct ArrayValue {
    pub shape: Box<[usize]>,
    pub(crate) base: ArrayStorage,
    pub(crate) strided: Option<Box<Strides>>,
}

impl PartialEq for ArrayValue {
    /// Two Arrays are equal when they have one dtype and shape and equal
    /// elements, wherever each keeps them.
    fn eq(&self, other: &Self) -> bool {
        if self.shape != other.shape || self.dtype() != other.dtype() {
            return false;
        }
        match (self.elements(), other.elements()) {
            (Ok(left), Ok(right)) => *left == *right,
            _ => false,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(i64)]
pub enum ArrayBinaryOp {
    Add = 0,
    Sub = 1,
    Mul = 2,
    Div = 3,
}

impl ArrayBinaryOp {
    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Add),
            1 => Some(Self::Sub),
            2 => Some(Self::Mul),
            3 => Some(Self::Div),
            _ => None,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Add => "addition",
            Self::Sub => "subtraction",
            Self::Mul => "multiplication",
            Self::Div => "division",
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(i64)]
pub enum IntegerArithmeticMode {
    Checked = 0,
    Wrapping = 1,
    Saturating = 2,
}

impl IntegerArithmeticMode {
    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Checked),
            1 => Some(Self::Wrapping),
            2 => Some(Self::Saturating),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(i64)]
pub enum ArrayReduction {
    Sum = 0,
    Min = 1,
    Max = 2,
    Mean = 3,
    /// `sum` with a float Array's elements added in the reordered,
    /// vectorized order of `array_simd` (ADR-0086).
    FastSum = 4,
    /// `mean` over that reordered sum.
    FastMean = 5,
}

impl ArrayReduction {
    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Sum),
            1 => Some(Self::Min),
            2 => Some(Self::Max),
            3 => Some(Self::Mean),
            4 => Some(Self::FastSum),
            5 => Some(Self::FastMean),
            _ => None,
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        const NAMES: [&str; 6] = ["sum", "min", "max", "mean", "fast_sum", "fast_mean"];
        NAMES[self as usize]
    }
}

/// Builds storage of the dtype of `$storage` from each variant's buffer.
macro_rules! array_storage_map {
    ($storage:expr, |$values:ident| $body:expr) => {
        match $storage {
            ArrayStorage::Int32($values) => ArrayStorage::Int32($body),
            ArrayStorage::Int64($values) => ArrayStorage::Int64($body),
            ArrayStorage::Float32($values) => ArrayStorage::Float32($body),
            ArrayStorage::Float64($values) => ArrayStorage::Float64($body),
            ArrayStorage::Bool($values) => ArrayStorage::Bool($body),
        }
    };
}

pub(crate) use array_storage_map;

impl ArrayStorage {
    /// Whether another Array reads this storage's buffer.
    pub fn is_shared(&self) -> bool {
        match self {
            Self::Int32(values) => values.is_shared(),
            Self::Int64(values) => values.is_shared(),
            Self::Float32(values) => values.is_shared(),
            Self::Float64(values) => values.is_shared(),
            Self::Bool(values) => values.is_shared(),
        }
    }
}

/// How one matrix product is laid over its operands (ADR-0090): the
/// matrix dimensions, the broadcast batch dimensions, and the result shape.
struct MatmulPlan {
    rows: usize,
    inner: usize,
    columns: usize,
    /// The broadcast batch dimensions.
    batch: Vec<usize>,
    /// Each operand's batch dimensions, padded on the left with ones.
    left_batch: Vec<usize>,
    right_batch: Vec<usize>,
    shape: Vec<usize>,
}

impl MatmulPlan {
    fn new(left: &[usize], right: &[usize]) -> Option<Self> {
        // A rank-1 left operand is one row, and a rank-1 right operand is
        // one column. Two rank-1 operands are a `dot`, not a product.
        let (left_lead, rows, inner, left_vector) = match left {
            [k] => (&left[..0], 1, *k, true),
            [lead @ .., n, k] => (lead, *n, *k, false),
            [] => return None,
        };
        let (right_lead, right_inner, columns, right_vector) = match right {
            [k] => (&right[..0], *k, 1, true),
            [lead @ .., k, m] => (lead, *k, *m, false),
            [] => return None,
        };
        if inner != right_inner || (left_vector && right_vector) {
            return None;
        }
        let rank = left_lead.len().max(right_lead.len());
        let pad = |lead: &[usize]| {
            let mut padded = vec![1; rank - lead.len()];
            padded.extend_from_slice(lead);
            padded
        };
        let (left_batch, right_batch) = (pad(left_lead), pad(right_lead));
        let mut batch = Vec::with_capacity(rank);
        for (&left, &right) in left_batch.iter().zip(&right_batch) {
            batch.push(match (left, right) {
                _ if left == right => left,
                (1, other) | (other, 1) => other,
                _ => return None,
            });
        }
        let mut shape = batch.clone();
        if !left_vector {
            shape.push(rows);
        }
        if !right_vector {
            shape.push(columns);
        }
        Some(Self {
            rows,
            inner,
            columns,
            batch,
            left_batch,
            right_batch,
            shape,
        })
    }

    fn result_len(&self) -> Option<usize> {
        self.shape
            .iter()
            .try_fold(1_usize, |len, &extent| len.checked_mul(extent))
    }

    /// Runs `product` once per batch position over that position's
    /// matrices. A failure reports its flat index in the whole result.
    fn each_product<T>(
        &self,
        left: &[T],
        right: &[T],
        output: &mut [T],
        mut product: impl FnMut(&[T], &[T], &mut [T]) -> std::result::Result<(), usize>,
    ) -> std::result::Result<(), usize> {
        let left_size = self.rows * self.inner;
        let right_size = self.inner * self.columns;
        let output_size = self.rows * self.columns;
        if output.is_empty() {
            return Ok(());
        }
        if self.batch.is_empty() {
            return product(left, right, output);
        }
        // The matrix an operand supplies at a batch position: a stretched
        // dimension always reads its one entry.
        let position = |index: &[usize], extents: &[usize]| {
            index.iter().zip(extents).fold(0, |flat, (&at, &extent)| {
                flat * extent + if extent == 1 { 0 } else { at }
            })
        };
        let mut index = vec![0_usize; self.batch.len()];
        for (number, output) in output.chunks_exact_mut(output_size).enumerate() {
            let left_at = position(&index, &self.left_batch) * left_size;
            let right_at = position(&index, &self.right_batch) * right_size;
            product(
                &left[left_at..left_at + left_size],
                &right[right_at..right_at + right_size],
                output,
            )
            .map_err(|flat| number * output_size + flat)?;
            for (at, &extent) in index.iter_mut().zip(&self.batch).rev() {
                *at += 1;
                if *at < extent {
                    break;
                }
                *at = 0;
            }
        }
        Ok(())
    }
}

impl ArrayValue {
    pub fn new(shape: Box<[usize]>, storage: ArrayStorage) -> Result<Self> {
        if shape.is_empty() {
            return Err(Diagnostic::coded(
                "AU4007",
                "array rank must be at least one",
            ));
        }
        let element_count = checked_array_element_count(&shape)?;
        if element_count != storage.len() {
            return Err(Diagnostic::coded(
                "AU4007",
                format!(
                    "array shape {:?} requires {element_count} values, but storage contains {}",
                    shape,
                    storage.len()
                ),
            ));
        }
        Ok(Self {
            shape,
            base: storage,
            strided: None,
        })
    }

    /// Whether the Array keeps exactly its elements in row-major order,
    /// which every Array but a strided view does.
    pub const fn is_contiguous(&self) -> bool {
        self.strided.is_none()
    }

    /// The row-major elements of a contiguous Array. Kernel results and
    /// constructed Arrays are contiguous; a view may not be, and is read
    /// through [`ArrayValue::elements`] instead.
    pub fn storage(&self) -> &ArrayStorage {
        assert!(
            self.is_contiguous(),
            "a strided Array view is read through `elements`"
        );
        &self.base
    }

    /// The Array's elements in row-major order: its own storage, or a
    /// fresh copy when the Array is a strided view.
    pub fn elements(&self) -> Result<Cow<'_, ArrayStorage>> {
        let Some(layout) = &self.strided else {
            return Ok(Cow::Borrowed(&self.base));
        };
        let len = self.len();
        Ok(Cow::Owned(array_storage_map!(&self.base, |values| {
            let mut packed = try_array_buffer(len, "array view copy")?;
            array_layout::gather(values, &self.shape, layout, &mut packed);
            packed.into()
        })))
    }

    /// Whether `self` and `other` read one element buffer.
    pub fn shares_buffer_with(&self, other: &Self) -> bool {
        match (&self.base, &other.base) {
            (ArrayStorage::Int32(left), ArrayStorage::Int32(right)) => {
                left.shares_buffer_with(right)
            }
            (ArrayStorage::Int64(left), ArrayStorage::Int64(right)) => {
                left.shares_buffer_with(right)
            }
            (ArrayStorage::Float32(left), ArrayStorage::Float32(right)) => {
                left.shares_buffer_with(right)
            }
            (ArrayStorage::Float64(left), ArrayStorage::Float64(right)) => {
                left.shares_buffer_with(right)
            }
            (ArrayStorage::Bool(left), ArrayStorage::Bool(right)) => left.shares_buffer_with(right),
            _ => false,
        }
    }

    /// Whether the Array reads only part of a larger buffer, as a slice of
    /// some rows or a stepped view does.
    pub fn is_partial_view(&self) -> bool {
        self.strided.is_some()
            || match &self.base {
                ArrayStorage::Int32(values) => values.is_partial(),
                ArrayStorage::Int64(values) => values.is_partial(),
                ArrayStorage::Float32(values) => values.is_partial(),
                ArrayStorage::Float64(values) => values.is_partial(),
                ArrayStorage::Bool(values) => values.is_partial(),
            }
    }

    /// A copy of the Array in a buffer of its own, holding exactly its
    /// elements in row-major order.
    pub fn detached(&self) -> Result<Self> {
        let len = self.len();
        let base = match &self.strided {
            // A row-major window is one run of the buffer.
            None => array_storage_map!(&self.base, |values| {
                let mut packed = try_array_buffer(len, "array view copy")?;
                packed.extend_from_slice(values);
                packed.into()
            }),
            Some(layout) => array_storage_map!(&self.base, |values| {
                let mut packed = try_array_buffer(len, "array view copy")?;
                array_layout::gather(values, &self.shape, layout, &mut packed);
                packed.into()
            }),
        };
        Ok(Self {
            shape: self.try_shape()?,
            base,
            strided: None,
        })
    }

    /// `array.clone()`: a whole Array shares its buffer with the copy. A
    /// view of part of a buffer is copied out instead, so the copy does
    /// not keep the larger buffer alive, and a later write to the source
    /// finds no view of it left.
    pub fn clone_member(&self) -> Result<Self> {
        if self.is_partial_view() {
            self.detached()
        } else {
            self.try_clone()
        }
    }

    /// The Array's storage for writing: row-major, and shared with no
    /// other Array. A strided view is packed first, and each buffer's
    /// `try_make_mut` copies a window that another Array still shares.
    pub(crate) fn elements_mut(&mut self) -> Result<&mut ArrayStorage> {
        if self.strided.is_some() {
            self.base = self.elements()?.into_owned();
            self.strided = None;
        }
        Ok(&mut self.base)
    }

    /// Makes the Array one row-major block that no other Array shares, so
    /// a foreign function may write its elements where they lie
    /// (ADR-0091).
    pub fn make_writable(&mut self) -> Result<()> {
        match self.elements_mut()? {
            ArrayStorage::Int32(values) => values.try_make_mut("Array pointer").map(|_| ()),
            ArrayStorage::Int64(values) => values.try_make_mut("Array pointer").map(|_| ()),
            ArrayStorage::Float32(values) => values.try_make_mut("Array pointer").map(|_| ()),
            ArrayStorage::Float64(values) => values.try_make_mut("Array pointer").map(|_| ()),
            ArrayStorage::Bool(values) => values.try_make_mut("Array pointer").map(|_| ()),
        }
    }

    /// Where each element lies in `base`: the view's own strides, or the
    /// row-major strides of a contiguous Array.
    pub(crate) fn layout(&self) -> Cow<'_, Strides> {
        match &self.strided {
            Some(layout) => Cow::Borrowed(&**layout),
            None => Cow::Owned(Strides {
                offset: 0,
                strides: array_layout::row_major_strides(&self.shape).into(),
            }),
        }
    }

    /// An Array of `shape` over `base` laid out by `layout`. A layout that
    /// is one row-major block becomes a contiguous window, so slices of
    /// whole rows and reshapes keep the fast paths.
    pub(crate) fn view(base: &ArrayStorage, shape: Box<[usize]>, layout: Strides) -> Self {
        if array_layout::is_row_major(&shape, &layout.strides) {
            let len = shape.iter().product::<usize>();
            let offset = if len == 0 { 0 } else { layout.offset };
            return Self {
                shape,
                base: array_storage_map!(base, |values| values.window(offset, len)),
                strided: None,
            };
        }
        Self {
            shape,
            base: base.clone(),
            strided: Some(Box::new(layout)),
        }
    }

    /// `view` from borrowed parts, which allocates a [`Strides`] record
    /// only for a layout that needs one.
    pub(crate) fn view_of(
        base: &ArrayStorage,
        shape: &[usize],
        offset: usize,
        strides: &[isize],
    ) -> Self {
        if array_layout::is_row_major(shape, strides) {
            let len = shape.iter().product::<usize>();
            let offset = if len == 0 { 0 } else { offset };
            return Self {
                shape: shape.into(),
                base: array_storage_map!(base, |values| values.window(offset, len)),
                strided: None,
            };
        }
        Self {
            shape: shape.into(),
            base: base.clone(),
            strided: Some(Box::new(Strides {
                offset,
                strides: strides.into(),
            })),
        }
    }

    pub fn from_vec(vector: &VecValue, shape: Option<&[usize]>) -> Result<Self> {
        let dtype = ArrayDType::from_type(&vector.element_type).ok_or_else(|| {
            Diagnostic::coded(
                "AU4007",
                format!(
                    "Array values require int32, int64, float32, float64, or bool elements, found `{}`",
                    vector.element_type
                ),
            )
        })?;
        let default_shape = [vector.elements.len()];
        let shape = shape.unwrap_or(&default_shape);
        let element_count = checked_array_shape(shape)?;
        if element_count != vector.elements.len() {
            return Err(Diagnostic::coded(
                "AU4007",
                format!(
                    "array shape {shape:?} requires {element_count} values, but storage contains {}",
                    vector.elements.len()
                ),
            ));
        }
        let shape = try_copy_array_storage(shape, "Array.from_list shape")?;
        Self::from_vec_with_shape(vector, dtype, shape)
    }

    fn from_vec_with_shape(
        vector: &VecValue,
        dtype: ArrayDType,
        shape: Box<[usize]>,
    ) -> Result<Self> {
        let storage = match dtype {
            ArrayDType::Int32 => ArrayStorage::Int32(
                try_collect_array_storage(vector.elements.len(), "Array.from_list", |index| {
                    array_int32_scalar(&vector.elements.at(index), index)
                })?
                .into(),
            ),
            ArrayDType::Int64 => ArrayStorage::Int64(
                try_collect_array_storage(vector.elements.len(), "Array.from_list", |index| {
                    array_int64_scalar(&vector.elements.at(index), index)
                })?
                .into(),
            ),
            ArrayDType::Float32 => ArrayStorage::Float32(
                try_collect_array_storage(vector.elements.len(), "Array.from_list", |index| {
                    array_float32_scalar(&vector.elements.at(index), index)
                })?
                .into(),
            ),
            ArrayDType::Float64 => ArrayStorage::Float64(
                try_collect_array_storage(vector.elements.len(), "Array.from_list", |index| {
                    array_float64_scalar(&vector.elements.at(index), index)
                })?
                .into(),
            ),
            ArrayDType::Bool => ArrayStorage::Bool(
                try_collect_array_storage(vector.elements.len(), "Array.from_list", |index| {
                    array_bool_scalar(&vector.elements.at(index), index)
                })?
                .into(),
            ),
        };
        Self::new(shape, storage)
    }

    pub fn from_values(
        element_type: &Type,
        shape: Box<[usize]>,
        elements: Vec<Value>,
    ) -> Result<Self> {
        let vector = VecValue {
            element_type: SharedType::from(element_type.clone()),
            elements: elements.into(),
            str_view: Default::default(),
        };
        let dtype = ArrayDType::from_type(element_type).ok_or_else(|| {
            Diagnostic::coded(
                "AU4007",
                format!(
                    "Array values require int32, int64, float32, float64, or bool elements, found `{element_type}`"
                ),
            )
        })?;
        Self::from_vec_with_shape(&vector, dtype, shape)
    }

    pub fn zeros(dtype: ArrayDType, shape: Box<[usize]>) -> Result<Self> {
        let len = checked_array_shape(&shape)?;
        let storage = match dtype {
            ArrayDType::Int32 => {
                ArrayStorage::Int32(try_filled_array_storage(len, 0, "Array.zeros")?.into())
            }
            ArrayDType::Int64 => {
                ArrayStorage::Int64(try_filled_array_storage(len, 0, "Array.zeros")?.into())
            }
            ArrayDType::Float32 => {
                ArrayStorage::Float32(try_filled_array_storage(len, 0.0, "Array.zeros")?.into())
            }
            ArrayDType::Float64 => {
                ArrayStorage::Float64(try_filled_array_storage(len, 0.0, "Array.zeros")?.into())
            }
            ArrayDType::Bool => {
                ArrayStorage::Bool(try_filled_array_storage(len, false, "Array.zeros")?.into())
            }
        };
        Self::new(shape, storage)
    }

    pub fn full(dtype: ArrayDType, shape: Box<[usize]>, value: &Value) -> Result<Self> {
        let mut array = Self::zeros(dtype, shape)?;
        array.fill(value.clone())?;
        Ok(array)
    }

    pub const fn dtype(&self) -> ArrayDType {
        self.base.dtype()
    }

    pub fn element_type(&self) -> Type {
        Type::named(self.dtype().runtime_type_name())
    }

    pub fn rank(&self) -> usize {
        self.shape.len()
    }

    pub fn len(&self) -> usize {
        match &self.strided {
            None => self.base.len(),
            Some(_) if self.shape.contains(&0) => 0,
            // A live shape's product was checked when the view was made.
            Some(_) => self.shape.iter().product(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn try_shape(&self) -> Result<Box<[usize]>> {
        try_copy_array_storage(&self.shape, "Array shape")
    }

    /// A copy of the Array. It shares the element buffer until either
    /// Array is written, so the copy costs the same for any length.
    pub fn try_clone(&self) -> Result<Self> {
        Ok(Self {
            shape: self.try_shape()?,
            base: self.base.clone(),
            strided: self.strided.clone(),
        })
    }

    pub fn shape_value(&self) -> Result<Value> {
        let mut elements = try_array_buffer(self.rank(), "Array.shape result")?;
        elements.extend(self.shape.iter().map(|dimension| {
            Value::Int(IntegerValue::from_i64(
                i64::try_from(*dimension).expect("live array dimensions fit the Aura int64 ABI"),
            ))
        }));
        Ok(Value::Vec(VecValue {
            element_type: SharedType::named("int64"),
            elements: elements.into(),
            str_view: Default::default(),
        }))
    }

    /// The element at row-major position `index`.
    pub fn value_at_flat(&self, index: usize) -> Value {
        let position = match &self.strided {
            None => index,
            Some(layout) => {
                let mut remaining = index;
                let mut position = layout.offset as isize;
                for (dimension, stride) in self.shape.iter().zip(layout.strides.iter()).rev() {
                    position += (remaining % dimension) as isize * stride;
                    remaining /= dimension;
                }
                position as usize
            }
        };
        self.value_at_position(position)
    }

    /// The element at `position` of the storage window.
    fn value_at_position(&self, position: usize) -> Value {
        match &self.base {
            ArrayStorage::Int32(values) => Value::Int(IntegerValue::from_i32(values[position])),
            ArrayStorage::Int64(values) => Value::Int(IntegerValue::from_i64(values[position])),
            ArrayStorage::Float32(values) => Value::Float(values[position] as f64),
            ArrayStorage::Float64(values) => Value::Float(values[position]),
            ArrayStorage::Bool(values) => Value::Bool(values[position]),
        }
    }

    pub fn get(&self, coordinates: &[i64]) -> Result<Value> {
        Ok(self.value_at_position(self.position(coordinates)?))
    }

    pub fn get_optional(&self, coordinates: &[i64]) -> Result<Option<Value>> {
        Ok(self
            .position(coordinates)
            .ok()
            .map(|position| self.value_at_position(position)))
    }

    pub fn set(&mut self, coordinates: &[i64], value: Value) -> Result<Value> {
        // The coordinates are checked before a view is packed, and packing
        // leaves the Array row-major, where the position is the flat index.
        let index = self.flat_index(coordinates)?;
        let previous = self.value_at_flat(index);
        match self.elements_mut()? {
            ArrayStorage::Int32(values) => {
                let value = array_int32_scalar(&value, index)?;
                values.try_make_mut("Array element write")?[index] = value;
            }
            ArrayStorage::Int64(values) => {
                let value = array_int64_scalar(&value, index)?;
                values.try_make_mut("Array element write")?[index] = value;
            }
            ArrayStorage::Float32(values) => {
                let value = array_float32_scalar(&value, index)?;
                values.try_make_mut("Array element write")?[index] = value;
            }
            ArrayStorage::Float64(values) => {
                let value = array_float64_scalar(&value, index)?;
                values.try_make_mut("Array element write")?[index] = value;
            }
            ArrayStorage::Bool(values) => {
                let value = array_bool_scalar(&value, index)?;
                values.try_make_mut("Array element write")?[index] = value;
            }
        }
        Ok(previous)
    }

    pub fn fill(&mut self, value: Value) -> Result<()> {
        // A view, or a buffer another Array shares, is replaced, not
        // copied first: every element is about to change.
        let len = self.len();
        let replace = self.strided.is_some();
        let filled = match &mut self.base {
            ArrayStorage::Int32(values) => {
                let value = array_int32_scalar(&value, 0)?;
                if replace || values.is_shared() {
                    Some(ArrayStorage::Int32(
                        try_filled_array_storage(len, value, "Array.fill")?.into(),
                    ))
                } else {
                    values.try_make_mut("Array.fill")?.fill(value);
                    None
                }
            }
            ArrayStorage::Int64(values) => {
                let value = array_int64_scalar(&value, 0)?;
                if replace || values.is_shared() {
                    Some(ArrayStorage::Int64(
                        try_filled_array_storage(len, value, "Array.fill")?.into(),
                    ))
                } else {
                    values.try_make_mut("Array.fill")?.fill(value);
                    None
                }
            }
            ArrayStorage::Float32(values) => {
                let value = array_float32_scalar(&value, 0)?;
                if replace || values.is_shared() {
                    Some(ArrayStorage::Float32(
                        try_filled_array_storage(len, value, "Array.fill")?.into(),
                    ))
                } else {
                    values.try_make_mut("Array.fill")?.fill(value);
                    None
                }
            }
            ArrayStorage::Float64(values) => {
                let value = array_float64_scalar(&value, 0)?;
                if replace || values.is_shared() {
                    Some(ArrayStorage::Float64(
                        try_filled_array_storage(len, value, "Array.fill")?.into(),
                    ))
                } else {
                    values.try_make_mut("Array.fill")?.fill(value);
                    None
                }
            }
            ArrayStorage::Bool(values) => {
                let value = array_bool_scalar(&value, 0)?;
                if replace || values.is_shared() {
                    Some(ArrayStorage::Bool(
                        try_filled_array_storage(len, value, "Array.fill")?.into(),
                    ))
                } else {
                    values.try_make_mut("Array.fill")?.fill(value);
                    None
                }
            }
        };
        if let Some(filled) = filled {
            self.base = filled;
            self.strided = None;
        }
        Ok(())
    }

    /// `array[start:end]`: the rows `start..end` along the first axis, as
    /// a view that shares this Array's buffer.
    pub fn slice_first_axis(&self, start: Option<i128>, end: Option<i128>) -> Result<Self> {
        let (start, end) = normalize_slice_bounds(start, end, self.shape[0])?;
        let layout = self.layout();
        let mut shape = self.try_shape()?;
        shape[0] = end - start;
        let offset = layout.offset as isize + start as isize * layout.strides[0];
        Ok(Self::view(
            &self.base,
            shape,
            Strides {
                offset: offset as usize,
                strides: layout.strides.clone(),
            },
        ))
    }

    pub fn binary(
        &self,
        other: &Self,
        operation: ArrayBinaryOp,
        mode: IntegerArithmeticMode,
    ) -> Result<Self> {
        let mismatch = || {
            Diagnostic::coded(
                "AU4007",
                format!(
                    "array operands require the same dtype and shapes that broadcast, found {:?} {} and {:?} {}",
                    self.shape,
                    self.dtype().runtime_type_name(),
                    other.shape,
                    other.dtype().runtime_type_name()
                ),
            )
        };
        if self.dtype() != other.dtype() {
            return Err(mismatch());
        }
        if !self.dtype().is_numeric() {
            return Err(mask_error("arithmetic"));
        }
        if self.shape == other.shape && self.strided.is_none() && other.strided.is_none() {
            // Two blocks of one shape are one run of the kernel.
            let shape = self.try_shape()?;
            let storage = array_simd::widest(
                #[inline(always)]
                || Self::binary_storage(&self.base, &other.base, operation, mode),
            )?;
            return Self::new(shape, storage);
        }
        let shape =
            array_layout::broadcast_shape(&self.shape, &other.shape).ok_or_else(mismatch)?;
        checked_array_element_count(&shape)?;
        let left = array_layout::broadcast_layout(&self.shape, &self.layout(), &shape);
        let right = array_layout::broadcast_layout(&other.shape, &other.layout(), &shape);
        let storage = array_simd::widest(
            #[inline(always)]
            || {
                array_elementwise::binary_storage(
                    &shape,
                    (&self.base, &left),
                    (&other.base, &right),
                    operation,
                    mode,
                )
            },
        )?;
        Self::new(shape.into(), storage)
    }

    #[inline(always)]
    fn binary_storage(
        left: &ArrayStorage,
        right: &ArrayStorage,
        operation: ArrayBinaryOp,
        mode: IntegerArithmeticMode,
    ) -> Result<ArrayStorage> {
        Ok(match (left, right) {
            (ArrayStorage::Int32(left), ArrayStorage::Int32(right)) => {
                ArrayStorage::Int32(array_integer_binary(left, right, operation, mode)?.into())
            }
            (ArrayStorage::Int64(left), ArrayStorage::Int64(right)) => {
                ArrayStorage::Int64(array_integer_binary(left, right, operation, mode)?.into())
            }
            (ArrayStorage::Float32(left), ArrayStorage::Float32(right)) => {
                ArrayStorage::Float32(array_float32_binary(left, right, operation, mode)?.into())
            }
            (ArrayStorage::Float64(left), ArrayStorage::Float64(right)) => {
                ArrayStorage::Float64(array_float64_binary(left, right, operation, mode)?.into())
            }
            _ => unreachable!("matching array dtypes imply matching storage variants"),
        })
    }

    pub fn scalar_binary(
        &self,
        scalar: &Value,
        scalar_left: bool,
        operation: ArrayBinaryOp,
        mode: IntegerArithmeticMode,
    ) -> Result<Self> {
        let shape = self.try_shape()?;
        let storage = match &self.strided {
            None => array_simd::widest(
                #[inline(always)]
                || Self::scalar_binary_storage(&self.base, scalar, scalar_left, operation, mode),
            )?,
            // A strided view is read where it lies, one run at a time.
            Some(layout) => array_simd::widest(
                #[inline(always)]
                || {
                    array_elementwise::scalar_binary_storage(
                        &self.shape,
                        (&self.base, layout),
                        scalar,
                        scalar_left,
                        operation,
                        mode,
                    )
                },
            )?,
        };
        Self::new(shape, storage)
    }

    #[inline(always)]
    fn scalar_binary_storage(
        elements: &ArrayStorage,
        scalar: &Value,
        scalar_left: bool,
        operation: ArrayBinaryOp,
        mode: IntegerArithmeticMode,
    ) -> Result<ArrayStorage> {
        Ok(match elements {
            ArrayStorage::Int32(values) => {
                let scalar = array_int32_scalar(scalar, 0)?;
                ArrayStorage::Int32(
                    array_integer_scalar_binary(values, scalar, scalar_left, operation, mode)?
                        .into(),
                )
            }
            ArrayStorage::Int64(values) => {
                let scalar = array_int64_scalar(scalar, 0)?;
                ArrayStorage::Int64(
                    array_integer_scalar_binary(values, scalar, scalar_left, operation, mode)?
                        .into(),
                )
            }
            ArrayStorage::Float32(values) => {
                let scalar = array_float32_scalar(scalar, 0)?;
                ArrayStorage::Float32(
                    array_float32_scalar_binary(values, scalar, scalar_left, operation, mode)?
                        .into(),
                )
            }
            ArrayStorage::Float64(values) => {
                let scalar = array_float64_scalar(scalar, 0)?;
                ArrayStorage::Float64(
                    array_float64_scalar_binary(values, scalar, scalar_left, operation, mode)?
                        .into(),
                )
            }
            ArrayStorage::Bool(_) => return Err(mask_error("arithmetic")),
        })
    }

    /// The sum of the products of matching elements of two Arrays of one
    /// shape and dtype (ADR-0086). A float Array adds the rounded products
    /// in the reordered order of `array_simd`. An integer Array is checked:
    /// the first product or running sum out of range reports `AU4002`.
    pub fn dot(&self, other: &Self) -> Result<Value> {
        if !self.dtype().is_numeric() {
            return Err(mask_error("dot"));
        }
        if self.shape != other.shape || self.dtype() != other.dtype() {
            return Err(Diagnostic::coded(
                "AU4007",
                format!(
                    "array dot requires the same shape and dtype, found {:?} {} and {:?} {}",
                    self.shape,
                    self.dtype().runtime_type_name(),
                    other.shape,
                    other.dtype().runtime_type_name()
                ),
            ));
        }
        let overflow = |index: usize| {
            Diagnostic::coded(
                "AU4002",
                format!("array dot overflowed at flat index {index}"),
            )
        };
        match (&*self.elements()?, &*other.elements()?) {
            (ArrayStorage::Int32(left), ArrayStorage::Int32(right)) => {
                array_simd::checked_integer_dot(left, right)
                    .map(|sum| Value::Int(IntegerValue::from_i32(sum)))
                    .map_err(overflow)
            }
            (ArrayStorage::Int64(left), ArrayStorage::Int64(right)) => {
                array_simd::checked_integer_dot(left, right)
                    .map(|sum| Value::Int(IntegerValue::from_i64(sum)))
                    .map_err(overflow)
            }
            (ArrayStorage::Float32(left), ArrayStorage::Float32(right)) => Ok(canonical_float(
                f64::from(array_simd::striped_dot(left, right)),
            )),
            (ArrayStorage::Float64(left), ArrayStorage::Float64(right)) => {
                Ok(canonical_float(array_simd::striped_dot(left, right)))
            }
            _ => unreachable!("matching array dtypes imply matching storage variants"),
        }
    }

    /// The matrix product of two Arrays of one dtype (ADR-0086, ADR-0090).
    /// The last two dimensions of an operand are a matrix, and a rank-1
    /// operand is one row on the left or one column on the right. Leading
    /// dimensions are a batch: they broadcast against each other, and the
    /// result holds one product per batch position. Each result element
    /// adds its products in ascending order of the inner index. An integer
    /// product is checked and reports `AU4002`.
    pub fn matmul(&self, other: &Self) -> Result<Self> {
        if !self.dtype().is_numeric() {
            return Err(mask_error("matmul"));
        }
        let mismatch = || {
            Diagnostic::coded(
                "AU4007",
                format!(
                    "array matmul requires shapes [.., n, k] and [.., k, m], [.., n, k] and [k], or [k] and [.., k, m] of one dtype with leading dimensions that broadcast, found {:?} {} and {:?} {}",
                    self.shape,
                    self.dtype().runtime_type_name(),
                    other.shape,
                    other.dtype().runtime_type_name()
                ),
            )
        };
        if self.dtype() != other.dtype() {
            return Err(mismatch());
        }
        let plan = MatmulPlan::new(&self.shape, &other.shape).ok_or_else(mismatch)?;
        let len = plan
            .result_len()
            .ok_or_else(|| array_allocation_error("array matmul result", usize::MAX))?;
        let (rows, inner, columns) = (plan.rows, plan.inner, plan.columns);
        let matrix_vector = other.rank() == 1;
        let overflow = |index: usize| {
            Diagnostic::coded(
                "AU4002",
                format!("array matmul overflowed at flat index {index}"),
            )
        };
        let storage = match (&*self.elements()?, &*other.elements()?) {
            (ArrayStorage::Int32(left), ArrayStorage::Int32(right)) => {
                let mut output = try_filled_array_storage(len, 0_i32, "array matmul result")?;
                plan.each_product(left, right, &mut output, |left, right, output| {
                    array_simd::integer_matmul(left, right, output, rows, inner, columns)
                })
                .map_err(overflow)?;
                ArrayStorage::Int32(output.into())
            }
            (ArrayStorage::Int64(left), ArrayStorage::Int64(right)) => {
                let mut output = try_filled_array_storage(len, 0_i64, "array matmul result")?;
                plan.each_product(left, right, &mut output, |left, right, output| {
                    array_simd::integer_matmul(left, right, output, rows, inner, columns)
                })
                .map_err(overflow)?;
                ArrayStorage::Int64(output.into())
            }
            (ArrayStorage::Float32(left), ArrayStorage::Float32(right)) => {
                let mut output = try_filled_array_storage(len, 0.0_f32, "array matmul result")?;
                let _ = plan.each_product(left, right, &mut output, |left, right, output| {
                    if matrix_vector {
                        array_simd::float_matrix_vector(left, right, output, rows, inner);
                    } else {
                        array_simd::float_matmul(left, right, output, rows, inner, columns);
                    }
                    Ok(())
                });
                ArrayStorage::Float32(output.into())
            }
            (ArrayStorage::Float64(left), ArrayStorage::Float64(right)) => {
                let mut output = try_filled_array_storage(len, 0.0_f64, "array matmul result")?;
                let _ = plan.each_product(left, right, &mut output, |left, right, output| {
                    if matrix_vector {
                        array_simd::float_matrix_vector(left, right, output, rows, inner);
                    } else {
                        array_simd::float_matmul(left, right, output, rows, inner, columns);
                    }
                    Ok(())
                });
                ArrayStorage::Float64(output.into())
            }
            _ => unreachable!("matching array dtypes imply matching storage variants"),
        };
        Self::new(plan.shape.into_boxed_slice(), storage)
    }

    pub fn reduce(&self, reduction: ArrayReduction) -> Result<Value> {
        if !self.dtype().is_numeric() {
            return Err(mask_error(reduction.name()));
        }
        if self.is_empty() {
            use ArrayReduction::{FastSum, Sum};
            return match (reduction, self.dtype()) {
                (Sum | FastSum, ArrayDType::Int32) => Ok(Value::Int(IntegerValue::from_i32(0))),
                (Sum | FastSum, ArrayDType::Int64) => Ok(Value::Int(IntegerValue::from_i64(0))),
                (Sum | FastSum, _) => Ok(Value::Float(0.0)),
                _ => Err(Diagnostic::coded(
                    "AU4007",
                    format!(
                        "cannot compute array {} over an empty array",
                        reduction.name()
                    ),
                )),
            };
        }
        // A reordered sum over one strided run reads the elements where
        // they lie.
        if let (
            Some(layout),
            ArrayStorage::Float64(values),
            [count],
            ArrayReduction::FastSum | ArrayReduction::FastMean,
        ) = (&self.strided, &self.base, &*self.shape, reduction)
        {
            let sum =
                array_simd::striped_sum_strided(values, layout.offset, layout.strides[0], *count);
            return Ok(canonical_float(if reduction == ArrayReduction::FastSum {
                sum
            } else {
                sum / *count as f64
            }));
        }
        match &*self.elements()? {
            ArrayStorage::Int32(values) => reduce_int32_array(values, reduction),
            ArrayStorage::Int64(values) => reduce_int64_array(values, reduction),
            ArrayStorage::Float32(values) => reduce_float32_array(values, reduction),
            ArrayStorage::Float64(values) => reduce_float64_array(values, reduction),
            ArrayStorage::Bool(_) => Err(mask_error(reduction.name())),
        }
    }

    pub fn render(&self) -> String {
        use std::fmt::Write;

        let mut text = format!(
            "Array[{}](shape={:?}, values=[",
            self.dtype().runtime_type_name(),
            self.shape
        );
        let mut separator = "";
        let mut append = |position: usize| {
            text.push_str(separator);
            separator = ", ";
            match &self.base {
                ArrayStorage::Int32(values) => write!(text, "{}", values[position]).unwrap(),
                ArrayStorage::Int64(values) => write!(text, "{}", values[position]).unwrap(),
                ArrayStorage::Float32(values) => text.push_str(&render_float32(values[position])),
                ArrayStorage::Float64(values) => text.push_str(&render_float(values[position])),
                ArrayStorage::Bool(values) => {
                    text.push_str(if values[position] { "true" } else { "false" })
                }
            }
        };
        if let Some(layout) = &self.strided {
            array_layout::walk_runs(&self.shape, [layout], |[start], [step], count| {
                for index in 0..count as isize {
                    append((start as isize + index * step) as usize);
                }
                true
            });
        } else {
            for position in 0..self.base.len() {
                append(position);
            }
        }
        text.push_str("])");
        text
    }

    /// Where the element at `coordinates` lies in the storage window.
    fn position(&self, coordinates: &[i64]) -> Result<usize> {
        let index = self.flat_index(coordinates)?;
        let Some(layout) = &self.strided else {
            return Ok(index);
        };
        let mut position = layout.offset as isize;
        for ((&coordinate, &dimension), &stride) in coordinates
            .iter()
            .zip(self.shape.iter())
            .zip(layout.strides.iter())
        {
            // `flat_index` checked each coordinate against its axis.
            let normalized = if coordinate < 0 {
                coordinate + dimension as i64
            } else {
                coordinate
            };
            position += normalized as isize * stride;
        }
        Ok(position as usize)
    }

    /// The row-major index of the element at `coordinates`.
    fn flat_index(&self, coordinates: &[i64]) -> Result<usize> {
        if coordinates.len() != self.rank() {
            return Err(Diagnostic::coded(
                "AU4007",
                format!(
                    "array rank {} requires {} coordinates, found {}",
                    self.rank(),
                    self.rank(),
                    coordinates.len()
                ),
            ));
        }
        let mut flat_index = 0_usize;
        for (axis, (&coordinate, &dimension)) in
            coordinates.iter().zip(self.shape.iter()).enumerate()
        {
            let normalized = normalize_array_coordinate(coordinate, axis, dimension)?;
            flat_index = flat_index
                .checked_mul(dimension)
                .and_then(|index| index.checked_add(normalized))
                .expect("validated array shapes and coordinates produce valid row-major offsets");
        }
        Ok(flat_index)
    }
}

/// The position `coordinate` names along an axis of `dimension` elements.
/// A negative coordinate counts from the end, once.
pub(crate) fn normalize_array_coordinate(
    coordinate: i64,
    axis: usize,
    dimension: usize,
) -> Result<usize> {
    let dimension_i128 = dimension as i128;
    let coordinate_i128 = coordinate as i128;
    let normalized = if coordinate_i128 < 0 {
        coordinate_i128 + dimension_i128
    } else {
        coordinate_i128
    };
    if !(0..dimension_i128).contains(&normalized) {
        return Err(Diagnostic::coded(
            "AU4003",
            format!(
                "array coordinate {coordinate} on axis {axis} normalizes to {normalized}, outside 0..{dimension}"
            ),
        ));
    }
    Ok(normalized as usize)
}

impl ArrayDType {
    pub fn from_type(ty: &Type) -> Option<Self> {
        match ty {
            Type::Named(name, arguments) if arguments.is_empty() => match name.as_str() {
                "int32" => Some(Self::Int32),
                "int64" => Some(Self::Int64),
                "float32" => Some(Self::Float32),
                "float64" => Some(Self::Float64),
                "bool" => Some(Self::Bool),
                _ => None,
            },
            _ => None,
        }
    }
}

/// The `AU4007` diagnostic for an operation a mask does not have.
pub(crate) fn mask_error(operation: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU4007",
        format!("array {operation} requires numeric elements, found bool"),
    )
}

pub(crate) fn array_bool_scalar(value: &Value, index: usize) -> Result<bool> {
    match value {
        Value::Bool(value) => Ok(*value),
        _ => Err(array_dtype_error(ArrayDType::Bool, value, index)),
    }
}

fn checked_array_shape(shape: &[usize]) -> Result<usize> {
    if shape.is_empty() {
        return Err(Diagnostic::coded(
            "AU4007",
            "array rank must be at least one",
        ));
    }
    checked_array_element_count(shape)
}

pub(crate) fn checked_array_element_count(shape: &[usize]) -> Result<usize> {
    let mut has_zero = false;
    let mut nonzero_product = 1_usize;
    for &dimension in shape {
        if dimension > i64::MAX as usize {
            return Err(Diagnostic::coded(
                "AU4005",
                format!("array dimension {dimension} exceeds the Aura int64 shape limit"),
            ));
        }
        if dimension == 0 {
            has_zero = true;
        } else {
            nonzero_product = nonzero_product
                .checked_mul(dimension)
                .filter(|&product| product <= isize::MAX as usize)
                .ok_or_else(|| {
                    Diagnostic::coded(
                        "AU4005",
                        format!("array shape product overflows host allocation bounds: {shape:?}"),
                    )
                })?;
        }
    }
    Ok(if has_zero { 0 } else { nonzero_product })
}

fn array_allocation_error(label: &str, len: usize) -> Diagnostic {
    Diagnostic::coded(
        "AU4005",
        format!("{label} could not allocate storage for {len} array elements"),
    )
}

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    static ARRAY_ALLOCATION_BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
}

#[cfg(any(test, feature = "test-support"))]
struct ArrayAllocationBudgetGuard(Option<usize>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for ArrayAllocationBudgetGuard {
    fn drop(&mut self) {
        ARRAY_ALLOCATION_BUDGET.with(|budget| budget.set(self.0));
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn with_array_allocation_budget<T>(
    successful_allocations: usize,
    operation: impl FnOnce() -> T,
) -> T {
    let previous =
        ARRAY_ALLOCATION_BUDGET.with(|budget| budget.replace(Some(successful_allocations)));
    let _guard = ArrayAllocationBudgetGuard(previous);
    operation()
}

pub fn try_array_buffer<T>(len: usize, label: &str) -> Result<Vec<T>> {
    crate::builtin_limit::check((len as u64).saturating_mul(std::mem::size_of::<T>() as u64))?;
    #[cfg(any(test, feature = "test-support"))]
    {
        let injected_failure = ARRAY_ALLOCATION_BUDGET.with(|budget| match budget.get() {
            Some(0) => true,
            Some(remaining) => {
                budget.set(Some(remaining - 1));
                false
            }
            None => false,
        });
        if injected_failure {
            return Err(array_allocation_error(label, len));
        }
    }
    let mut values = Vec::new();
    values
        .try_reserve_exact(len)
        .map_err(|_| array_allocation_error(label, len))?;
    Ok(values)
}

pub(crate) fn try_filled_array_storage<T: Clone>(
    len: usize,
    value: T,
    label: &str,
) -> Result<Box<[T]>> {
    let mut values = try_array_buffer(len, label)?;
    values.resize(len, value);
    Ok(values.into_boxed_slice())
}

fn try_copy_array_storage<T: Copy>(values: &[T], label: &str) -> Result<Box<[T]>> {
    let mut copy = try_array_buffer(values.len(), label)?;
    copy.extend_from_slice(values);
    Ok(copy.into_boxed_slice())
}

fn try_collect_array_storage<T>(
    len: usize,
    label: &str,
    mut value_at: impl FnMut(usize) -> Result<T>,
) -> Result<Box<[T]>> {
    let mut values = try_array_buffer(len, label)?;
    for index in 0..len {
        values.push(value_at(index)?);
    }
    Ok(values.into_boxed_slice())
}

fn array_dtype_error(expected: ArrayDType, value: &Value, index: usize) -> Diagnostic {
    Diagnostic::coded(
        "AU4007",
        format!(
            "array {} storage requires {} scalar at flat index {index}, found {}",
            expected.runtime_type_name(),
            expected.runtime_type_name(),
            value.render(),
        ),
    )
}

pub(crate) fn array_int32_scalar(value: &Value, index: usize) -> Result<i32> {
    let Value::Int(value) = value else {
        return Err(array_dtype_error(ArrayDType::Int32, value, index));
    };
    if !matches!(value.runtime_kind(), None | Some(IntegerKind::Int32)) {
        return Err(array_dtype_error(
            ArrayDType::Int32,
            &Value::Int(*value),
            index,
        ));
    }
    value
        .as_i128()
        .and_then(|value| i32::try_from(value).ok())
        .ok_or_else(|| array_dtype_error(ArrayDType::Int32, &Value::Int(*value), index))
}

pub(crate) fn array_int64_scalar(value: &Value, index: usize) -> Result<i64> {
    let Value::Int(value) = value else {
        return Err(array_dtype_error(ArrayDType::Int64, value, index));
    };
    if !matches!(value.runtime_kind(), None | Some(IntegerKind::Int64)) {
        return Err(array_dtype_error(
            ArrayDType::Int64,
            &Value::Int(*value),
            index,
        ));
    }
    value
        .as_i128()
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(|| array_dtype_error(ArrayDType::Int64, &Value::Int(*value), index))
}

pub(crate) fn array_float32_scalar(value: &Value, index: usize) -> Result<f32> {
    match value {
        Value::Float(value) => Ok(*value as f32),
        _ => Err(array_dtype_error(ArrayDType::Float32, value, index)),
    }
}

pub(crate) fn array_float64_scalar(value: &Value, index: usize) -> Result<f64> {
    match value {
        Value::Float(value) => Ok(*value),
        _ => Err(array_dtype_error(ArrayDType::Float64, value, index)),
    }
}

fn array_arithmetic_error(
    code: &'static str,
    operation: ArrayBinaryOp,
    index: usize,
    detail: &'static str,
) -> Diagnostic {
    Diagnostic::coded(
        code,
        format!("array {} {detail} at flat index {index}", operation.name()),
    )
}

/// The primitive integer operations an `int32` or `int64` Array kernel
/// runs on its storage.
pub(crate) trait ArrayInteger: Copy + Default + std::ops::BitOr<Output = Self> {
    /// The wrapped result, and a mask that is negative when the exact
    /// result overflowed.
    fn overflowing(self, rhs: Self, operation: ArrayBinaryOp) -> (Self, Self);
    fn is_negative(self) -> bool;
    fn wrapping(self, rhs: Self, operation: ArrayBinaryOp) -> Self;
    fn saturating(self, rhs: Self, operation: ArrayBinaryOp) -> Self;
}

macro_rules! array_integer {
    ($($ty:ty),*) => {$(
        impl ArrayInteger for $ty {
            #[inline(always)]
            fn overflowing(self, rhs: Self, operation: ArrayBinaryOp) -> (Self, Self) {
                // Sign masks vectorize, where the carry flag does not.
                match operation {
                    ArrayBinaryOp::Add => {
                        let sum = self.wrapping_add(rhs);
                        (sum, (self ^ sum) & (rhs ^ sum))
                    }
                    ArrayBinaryOp::Sub => {
                        let difference = self.wrapping_sub(rhs);
                        (difference, (self ^ rhs) & (self ^ difference))
                    }
                    _ => {
                        let (product, overflow) = self.overflowing_mul(rhs);
                        (product, -(overflow as Self))
                    }
                }
            }

            #[inline(always)]
            fn is_negative(self) -> bool {
                self < 0
            }

            #[inline(always)]
            fn wrapping(self, rhs: Self, operation: ArrayBinaryOp) -> Self {
                match operation {
                    ArrayBinaryOp::Add => self.wrapping_add(rhs),
                    ArrayBinaryOp::Sub => self.wrapping_sub(rhs),
                    _ => self.wrapping_mul(rhs),
                }
            }

            #[inline(always)]
            fn saturating(self, rhs: Self, operation: ArrayBinaryOp) -> Self {
                match operation {
                    ArrayBinaryOp::Add => self.saturating_add(rhs),
                    ArrayBinaryOp::Sub => self.saturating_sub(rhs),
                    _ => self.saturating_mul(rhs),
                }
            }
        }
    )*};
}

array_integer!(i32, i64);

/// Elements per block of an integer kernel. A checked block is computed in
/// full with its overflow flags combined, and only a block that overflowed
/// is scanned again for its first failing element.
const ARRAY_KERNEL_BLOCK: usize = 256;

fn integer_array_division_error() -> Diagnostic {
    Diagnostic::coded(
        "AU4001",
        "array division is supported only for float32 and float64",
    )
}

/// One operand of an elementwise Array kernel: an array's storage, or a
/// scalar repeated for every element.
#[derive(Clone, Copy)]
pub(crate) enum ArrayLanes<'a, T> {
    Array(&'a [T]),
    Scalar(T),
}

impl<'a, T: Copy> ArrayLanes<'a, T> {
    /// The operand's elements `start..start + len`. A scalar fills `buffer`
    /// once and lends its prefix, so every block zips two slices.
    #[inline(always)]
    fn block(&self, buffer: &'a [T], start: usize, len: usize) -> &'a [T] {
        match self {
            Self::Array(values) => &values[start..start + len],
            Self::Scalar(_) => &buffer[..len],
        }
    }
}

/// Runs one integer kernel over `len` element pairs. Wrapping and
/// saturating modes cannot fail. Checked mode reports the first overflowing
/// flat index, as an element-by-element loop would. The operation is fixed
/// in each closure, so every block loop compiles to straight-line code.
#[inline(always)]
fn integer_array_kernel<T: ArrayInteger + Default>(
    len: usize,
    left: ArrayLanes<'_, T>,
    right: ArrayLanes<'_, T>,
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<Vec<T>> {
    let mut output = try_array_buffer(len, "array arithmetic result")?;
    integer_array_kernel_into(&mut output, 0, len, left, right, operation, mode)?;
    Ok(output)
}

/// `integer_array_kernel` appending to `output`, which has room for `len`
/// more elements. `base` is the flat index of the first pair, for the
/// index an overflow reports.
#[inline(always)]
pub(crate) fn integer_array_kernel_into<T: ArrayInteger + Default>(
    output: &mut Vec<T>,
    base: usize,
    len: usize,
    left: ArrayLanes<'_, T>,
    right: ArrayLanes<'_, T>,
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<()> {
    use ArrayBinaryOp::{Add, Mul, Sub};
    use IntegerArithmeticMode::{Checked, Saturating, Wrapping};
    if operation == ArrayBinaryOp::Div {
        return if len == 0 {
            Ok(())
        } else {
            Err(integer_array_division_error())
        };
    }
    let blocks = IntegerBlocks { left, right, len };
    let first_overflow = match (mode, operation) {
        (Checked, Add) => blocks.checked(output, |l, r| l.overflowing(r, Add)),
        (Checked, Sub) => blocks.checked(output, |l, r| l.overflowing(r, Sub)),
        (Checked, _) => blocks.checked(output, |l, r| l.overflowing(r, Mul)),
        (Wrapping, Add) => blocks.exact(output, |l, r| l.wrapping(r, Add)),
        (Wrapping, Sub) => blocks.exact(output, |l, r| l.wrapping(r, Sub)),
        (Wrapping, _) => blocks.exact(output, |l, r| l.wrapping(r, Mul)),
        (Saturating, Add) => blocks.exact(output, |l, r| l.saturating(r, Add)),
        (Saturating, Sub) => blocks.exact(output, |l, r| l.saturating(r, Sub)),
        (Saturating, _) => blocks.exact(output, |l, r| l.saturating(r, Mul)),
    };
    match first_overflow {
        Some(index) => Err(array_arithmetic_error(
            "AU4002",
            operation,
            base + index,
            "overflowed",
        )),
        None => Ok(()),
    }
}

/// One float kernel over `len` element pairs, appended to `output`, which
/// has room for them. `base` is the flat index of the first pair, for the
/// index a zero divisor reports. The operation is fixed in each loop, so
/// every loop vectorizes.
#[inline(always)]
pub(crate) fn float_array_kernel_into<T>(
    output: &mut Vec<T>,
    base: usize,
    len: usize,
    left: ArrayLanes<'_, T>,
    right: ArrayLanes<'_, T>,
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<()>
where
    T: Copy
        + Default
        + PartialEq
        + std::ops::Add<Output = T>
        + std::ops::Sub<Output = T>
        + std::ops::Mul<Output = T>
        + std::ops::Div<Output = T>,
{
    use ArrayLanes::{Array, Scalar};
    validate_float_array_mode(mode)?;
    if operation == ArrayBinaryOp::Div {
        let zero = T::default();
        let index = match right {
            Array(values) => values[..len].iter().position(|value| *value == zero),
            Scalar(scalar) => (scalar == zero && len > 0).then_some(0),
        };
        if let Some(index) = index {
            return Err(array_arithmetic_error(
                "AU4004",
                operation,
                base + index,
                "has a zero divisor",
            ));
        }
    }
    macro_rules! each_pair {
        ($apply:expr) => {
            match (left, right) {
                (Array(left), Array(right)) => output.extend(
                    left[..len]
                        .iter()
                        .zip(&right[..len])
                        .map(|(&left, &right)| $apply(left, right)),
                ),
                (Array(left), Scalar(right)) => {
                    output.extend(left[..len].iter().map(|&left| $apply(left, right)))
                }
                (Scalar(left), Array(right)) => {
                    output.extend(right[..len].iter().map(|&right| $apply(left, right)))
                }
                (Scalar(left), Scalar(right)) => {
                    output.extend(std::iter::repeat_n($apply(left, right), len))
                }
            }
        };
    }
    match operation {
        ArrayBinaryOp::Add => each_pair!(|left: T, right: T| left + right),
        ArrayBinaryOp::Sub => each_pair!(|left: T, right: T| left - right),
        ArrayBinaryOp::Mul => each_pair!(|left: T, right: T| left * right),
        ArrayBinaryOp::Div => each_pair!(|left: T, right: T| left / right),
    }
    Ok(())
}

/// The two operands of an integer kernel, walked in blocks.
struct IntegerBlocks<'a, T> {
    left: ArrayLanes<'a, T>,
    right: ArrayLanes<'a, T>,
    len: usize,
}

impl<T: Copy + Default> IntegerBlocks<'_, T> {
    /// Calls `run` with the flat start of each block and both operands'
    /// elements there, until `run` returns `false`.
    #[inline(always)]
    fn each_block(&self, mut run: impl FnMut(usize, &[T], &[T]) -> bool) {
        let fill = |lanes: ArrayLanes<'_, T>| match lanes {
            ArrayLanes::Scalar(scalar) => [scalar; ARRAY_KERNEL_BLOCK],
            ArrayLanes::Array(_) => [T::default(); ARRAY_KERNEL_BLOCK],
        };
        let (left_buffer, right_buffer) = (fill(self.left), fill(self.right));
        for start in (0..self.len).step_by(ARRAY_KERNEL_BLOCK) {
            let block_len = ARRAY_KERNEL_BLOCK.min(self.len - start);
            let lhs = self.left.block(&left_buffer, start, block_len);
            let rhs = self.right.block(&right_buffer, start, block_len);
            if !run(start, lhs, rhs) {
                return;
            }
        }
    }

    /// Appends `apply` of each pair to `output`, and returns the flat index
    /// of the first pair that overflows.
    #[inline(always)]
    fn checked(&self, output: &mut Vec<T>, apply: impl Fn(T, T) -> (T, T)) -> Option<usize>
    where
        T: ArrayInteger,
    {
        let mut first = None;
        let mut values = [T::default(); ARRAY_KERNEL_BLOCK];
        self.each_block(|start, lhs, rhs| {
            let mut mask = T::default();
            for ((slot, &l), &r) in values[..lhs.len()].iter_mut().zip(lhs).zip(rhs) {
                let (value, overflow) = apply(l, r);
                *slot = value;
                mask = mask | overflow;
            }
            if mask.is_negative() {
                first = lhs
                    .iter()
                    .zip(rhs)
                    .position(|(&l, &r)| apply(l, r).1.is_negative())
                    .map(|offset| start + offset);
                return false;
            }
            output.extend_from_slice(&values[..lhs.len()]);
            true
        });
        first
    }

    #[inline(always)]
    fn exact(&self, output: &mut Vec<T>, apply: impl Fn(T, T) -> T) -> Option<usize> {
        self.each_block(|_, lhs, rhs| {
            output.extend(lhs.iter().zip(rhs).map(|(&l, &r)| apply(l, r)));
            true
        });
        None
    }
}

#[inline(always)]
fn array_integer_binary<T: ArrayInteger + Default>(
    left: &[T],
    right: &[T],
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<Vec<T>> {
    integer_array_kernel(
        left.len(),
        ArrayLanes::Array(left),
        ArrayLanes::Array(&right[..left.len()]),
        operation,
        mode,
    )
}

#[inline(always)]
fn array_integer_scalar_binary<T: ArrayInteger + Default>(
    values: &[T],
    scalar: T,
    scalar_left: bool,
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<Vec<T>> {
    let (left, right) = if scalar_left {
        (ArrayLanes::Scalar(scalar), ArrayLanes::Array(values))
    } else {
        (ArrayLanes::Array(values), ArrayLanes::Scalar(scalar))
    };
    integer_array_kernel(values.len(), left, right, operation, mode)
}

/// The checked sum of an integer Array, in order. A block whose running
/// sum cannot leave `min..=max`, given its largest magnitude, is added with
/// one vectorized pass. Any other block is added element by element to
/// find the first prefix that overflows.
#[inline(always)]
fn checked_integer_array_sum<T: ArrayInteger + Ord + Into<i128>>(
    values: &[T],
    min: i128,
    max: i128,
) -> Result<i128> {
    let mut sum = 0_i128;
    for (block_index, block) in values.chunks(ARRAY_KERNEL_BLOCK).enumerate() {
        let first = block[0];
        let (low, high, block_sum) =
            block[1..]
                .iter()
                .fold((first, first, first), |(low, high, sum), &value| {
                    (
                        low.min(value),
                        high.max(value),
                        sum.wrapping(value, ArrayBinaryOp::Add),
                    )
                });
        let largest = Into::<i128>::into(low)
            .abs()
            .max(Into::<i128>::into(high).abs());
        let bound = largest * block.len() as i128;
        if sum - bound >= min && sum + bound <= max {
            sum += Into::<i128>::into(block_sum);
            continue;
        }
        for (offset, value) in block.iter().enumerate() {
            sum += (*value).into();
            if sum < min || sum > max {
                return Err(array_arithmetic_error(
                    "AU4002",
                    ArrayBinaryOp::Add,
                    block_index * ARRAY_KERNEL_BLOCK + offset,
                    "overflowed",
                ));
            }
        }
    }
    Ok(sum)
}

fn validate_float_array_mode(mode: IntegerArithmeticMode) -> Result<()> {
    if mode != IntegerArithmeticMode::Checked {
        return Err(Diagnostic::coded(
            "AU4001",
            "wrapping and saturating modes are supported only for integer arrays",
        ));
    }
    Ok(())
}

// Keep allocation and divisor validation before publishing any output.
// Hoist operation selection out of the slice loop so LLVM can vectorize
// independent elements; reductions below deliberately retain their order.
#[inline(always)]
fn array_float32_binary(
    left: &[f32],
    right: &[f32],
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<Vec<f32>> {
    validate_float_array_mode(mode)?;
    let mut output = try_array_buffer(left.len(), "array arithmetic result")?;
    match operation {
        ArrayBinaryOp::Add => {
            output.extend(left.iter().zip(right).map(|(&left, &right)| left + right))
        }
        ArrayBinaryOp::Sub => {
            output.extend(left.iter().zip(right).map(|(&left, &right)| left - right))
        }
        ArrayBinaryOp::Mul => {
            output.extend(left.iter().zip(right).map(|(&left, &right)| left * right))
        }
        ArrayBinaryOp::Div => {
            if let Some(index) = right.iter().position(|value| *value == 0.0) {
                return Err(array_arithmetic_error(
                    "AU4004",
                    operation,
                    index,
                    "has a zero divisor",
                ));
            }
            output.extend(left.iter().zip(right).map(|(&left, &right)| left / right));
        }
    }
    Ok(output)
}

#[inline(always)]
fn array_float32_scalar_binary(
    values: &[f32],
    scalar: f32,
    scalar_left: bool,
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<Vec<f32>> {
    validate_float_array_mode(mode)?;
    let mut output = try_array_buffer(values.len(), "array arithmetic result")?;
    if operation == ArrayBinaryOp::Div {
        let zero = if scalar_left {
            values.iter().position(|value| *value == 0.0)
        } else {
            (scalar == 0.0 && !values.is_empty()).then_some(0)
        };
        if let Some(index) = zero {
            return Err(array_arithmetic_error(
                "AU4004",
                operation,
                index,
                "has a zero divisor",
            ));
        }
    }
    match (operation, scalar_left) {
        (ArrayBinaryOp::Add, false) => output.extend(values.iter().map(|&value| value + scalar)),
        (ArrayBinaryOp::Add, true) => output.extend(values.iter().map(|&value| scalar + value)),
        (ArrayBinaryOp::Sub, false) => output.extend(values.iter().map(|&value| value - scalar)),
        (ArrayBinaryOp::Sub, true) => output.extend(values.iter().map(|&value| scalar - value)),
        (ArrayBinaryOp::Mul, false) => output.extend(values.iter().map(|&value| value * scalar)),
        (ArrayBinaryOp::Mul, true) => output.extend(values.iter().map(|&value| scalar * value)),
        (ArrayBinaryOp::Div, false) => output.extend(values.iter().map(|&value| value / scalar)),
        (ArrayBinaryOp::Div, true) => output.extend(values.iter().map(|&value| scalar / value)),
    }
    Ok(output)
}

#[inline(always)]
fn array_float64_binary(
    left: &[f64],
    right: &[f64],
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<Vec<f64>> {
    validate_float_array_mode(mode)?;
    let mut output = try_array_buffer(left.len(), "array arithmetic result")?;
    match operation {
        ArrayBinaryOp::Add => {
            output.extend(left.iter().zip(right).map(|(&left, &right)| left + right))
        }
        ArrayBinaryOp::Sub => {
            output.extend(left.iter().zip(right).map(|(&left, &right)| left - right))
        }
        ArrayBinaryOp::Mul => {
            output.extend(left.iter().zip(right).map(|(&left, &right)| left * right))
        }
        ArrayBinaryOp::Div => {
            if let Some(index) = right.iter().position(|value| *value == 0.0) {
                return Err(array_arithmetic_error(
                    "AU4004",
                    operation,
                    index,
                    "has a zero divisor",
                ));
            }
            output.extend(left.iter().zip(right).map(|(&left, &right)| left / right));
        }
    }
    Ok(output)
}

#[inline(always)]
fn array_float64_scalar_binary(
    values: &[f64],
    scalar: f64,
    scalar_left: bool,
    operation: ArrayBinaryOp,
    mode: IntegerArithmeticMode,
) -> Result<Vec<f64>> {
    validate_float_array_mode(mode)?;
    let mut output = try_array_buffer(values.len(), "array arithmetic result")?;
    if operation == ArrayBinaryOp::Div {
        let zero = if scalar_left {
            values.iter().position(|value| *value == 0.0)
        } else {
            (scalar == 0.0 && !values.is_empty()).then_some(0)
        };
        if let Some(index) = zero {
            return Err(array_arithmetic_error(
                "AU4004",
                operation,
                index,
                "has a zero divisor",
            ));
        }
    }
    match (operation, scalar_left) {
        (ArrayBinaryOp::Add, false) => output.extend(values.iter().map(|&value| value + scalar)),
        (ArrayBinaryOp::Add, true) => output.extend(values.iter().map(|&value| scalar + value)),
        (ArrayBinaryOp::Sub, false) => output.extend(values.iter().map(|&value| value - scalar)),
        (ArrayBinaryOp::Sub, true) => output.extend(values.iter().map(|&value| scalar - value)),
        (ArrayBinaryOp::Mul, false) => output.extend(values.iter().map(|&value| value * scalar)),
        (ArrayBinaryOp::Mul, true) => output.extend(values.iter().map(|&value| scalar * value)),
        (ArrayBinaryOp::Div, false) => output.extend(values.iter().map(|&value| value / scalar)),
        (ArrayBinaryOp::Div, true) => output.extend(values.iter().map(|&value| scalar / value)),
    }
    Ok(output)
}

pub(crate) fn reduce_int32_array(values: &[i32], reduction: ArrayReduction) -> Result<Value> {
    use array_simd::widest;
    match reduction {
        ArrayReduction::Sum | ArrayReduction::FastSum => {
            let sum = widest(
                #[inline(always)]
                || checked_integer_array_sum(values, i32::MIN.into(), i32::MAX.into()),
            )?;
            Ok(Value::Int(IntegerValue::from_i32(sum as i32)))
        }
        ArrayReduction::Min => Ok(Value::Int(IntegerValue::from_i32(
            widest(
                #[inline(always)]
                || values.iter().copied().min(),
            )
            .expect("empty arrays were rejected"),
        ))),
        ArrayReduction::Max => Ok(Value::Int(IntegerValue::from_i32(
            widest(
                #[inline(always)]
                || values.iter().copied().max(),
            )
            .expect("empty arrays were rejected"),
        ))),
        ArrayReduction::Mean => {
            let sum = values
                .iter()
                .fold(0.0_f64, |sum, value| sum + *value as f64);
            Ok(Value::Float(sum / values.len() as f64))
        }
        ArrayReduction::FastMean => Ok(Value::Float(
            array_simd::striped_sum_i32_as_f64(values) / values.len() as f64,
        )),
    }
}

pub(crate) fn reduce_int64_array(values: &[i64], reduction: ArrayReduction) -> Result<Value> {
    use array_simd::widest;
    match reduction {
        ArrayReduction::Sum | ArrayReduction::FastSum => {
            let sum = widest(
                #[inline(always)]
                || checked_integer_array_sum(values, i64::MIN.into(), i64::MAX.into()),
            )?;
            Ok(Value::Int(IntegerValue::from_i64(sum as i64)))
        }
        ArrayReduction::Min => Ok(Value::Int(IntegerValue::from_i64(
            widest(
                #[inline(always)]
                || values.iter().copied().min(),
            )
            .expect("empty arrays were rejected"),
        ))),
        ArrayReduction::Max => Ok(Value::Int(IntegerValue::from_i64(
            widest(
                #[inline(always)]
                || values.iter().copied().max(),
            )
            .expect("empty arrays were rejected"),
        ))),
        ArrayReduction::Mean => {
            let sum = values
                .iter()
                .fold(0.0_f64, |sum, value| sum + *value as f64);
            Ok(Value::Float(sum / values.len() as f64))
        }
        ArrayReduction::FastMean => Ok(Value::Float(
            array_simd::striped_sum_i64_as_f64(values) / values.len() as f64,
        )),
    }
}

/// A float reduction's result, with every NaN the one canonical NaN.
fn canonical_float(value: f64) -> Value {
    Value::Float(if value.is_nan() { f64::NAN } else { value })
}

/// A left-to-right float reduction's result. A NaN element gives the one
/// canonical NaN, and it makes every later sum NaN, so `has_nan` is only
/// asked for when `result` is NaN.
#[inline(always)]
fn strict_float_result(result: f64, has_nan: impl FnOnce() -> bool) -> Value {
    Value::Float(if result.is_nan() && has_nan() {
        f64::NAN
    } else {
        result
    })
}

pub(crate) fn reduce_float32_array(values: &[f32], reduction: ArrayReduction) -> Result<Value> {
    Ok(match reduction {
        ArrayReduction::Min => {
            canonical_float(array_simd::float_min(values).map_or(f64::NAN, f64::from))
        }
        ArrayReduction::Max => {
            canonical_float(array_simd::float_max(values).map_or(f64::NAN, f64::from))
        }
        ArrayReduction::FastSum => canonical_float(f64::from(array_simd::striped_sum(values))),
        ArrayReduction::FastMean => {
            canonical_float(array_simd::striped_sum_f64(values) / values.len() as f64)
        }
        ArrayReduction::Sum | ArrayReduction::Mean => {
            let result = if reduction == ArrayReduction::Sum {
                f64::from(values.iter().fold(0.0_f32, |sum, value| sum + *value))
            } else {
                let sum = values
                    .iter()
                    .fold(0.0_f64, |sum, value| sum + f64::from(*value));
                sum / values.len() as f64
            };
            strict_float_result(result, || values.iter().any(|value| value.is_nan()))
        }
    })
}

pub(crate) fn reduce_float64_array(values: &[f64], reduction: ArrayReduction) -> Result<Value> {
    Ok(match reduction {
        ArrayReduction::Min => canonical_float(array_simd::float_min(values).unwrap_or(f64::NAN)),
        ArrayReduction::Max => canonical_float(array_simd::float_max(values).unwrap_or(f64::NAN)),
        ArrayReduction::FastSum => canonical_float(array_simd::striped_sum(values)),
        ArrayReduction::FastMean => {
            canonical_float(array_simd::striped_sum(values) / values.len() as f64)
        }
        ArrayReduction::Sum | ArrayReduction::Mean => {
            let sum = values.iter().fold(0.0_f64, |sum, value| sum + *value);
            let result = if reduction == ArrayReduction::Sum {
                sum
            } else {
                sum / values.len() as f64
            };
            strict_float_result(result, || values.iter().any(|value| value.is_nan()))
        }
    })
}

fn normalize_slice_endpoint(
    supplied: Option<i128>,
    default: i128,
    label: &str,
    len: i128,
) -> Result<usize> {
    let supplied = supplied.unwrap_or(default);
    let normalized = if supplied < 0 {
        // `len` is non-negative, so adding it to a negative i128 cannot
        // overflow either end of the signed range.
        len + supplied
    } else {
        supplied
    };
    if !(0..=len).contains(&normalized) {
        let message = if supplied < 0 {
            format!("slice {label} `{supplied}` normalizes to `{normalized}`, outside `0..={len}`")
        } else {
            format!("slice {label} `{supplied}` is outside `0..={len}`")
        };
        return Err(Diagnostic::coded("AU4003", message));
    }
    // Aura's supported hosts have pointer widths smaller than i128, and
    // `normalized <= len` where `len` came from a live usize.
    Ok(normalized as usize)
}

#[inline]
pub fn normalize_slice_bounds(
    start: Option<i128>,
    end: Option<i128>,
    len: usize,
) -> Result<(usize, usize)> {
    // Endpoints already in order inside the sequence need no adjusting,
    // which the caller finds out with no call; any others take the call.
    if let (Some(start @ 0..), Some(end @ 0..)) = (start, end) {
        if start <= end && end <= len as i128 {
            return Ok((start as usize, end as usize));
        }
    }
    adjusted_slice_bounds(start, end, len)
}

/// [`normalize_slice_bounds`] of endpoints that are missing, negative, out
/// of order, or past the end.
#[inline(never)]
fn adjusted_slice_bounds(
    start: Option<i128>,
    end: Option<i128>,
    len: usize,
) -> Result<(usize, usize)> {
    // Every supported Rust pointer width fits losslessly in i128.
    let len = len as i128;
    let start = normalize_slice_endpoint(start, 0, "start", len)?;
    let end = normalize_slice_endpoint(end, len, "end", len)?;
    if start > end {
        return Err(Diagnostic::coded(
            "AU4003",
            format!("slice start `{start}` is greater than slice end `{end}`"),
        ));
    }
    Ok((start, end))
}

/// Store a retained slice compactly if every element round-trips through
/// a signed 16-bit word. Ordinary slices keep the source's native layout.
pub(crate) fn snapshot_vec_owned(
    vector: &VecValue,
    start: Option<i128>,
    end: Option<i128>,
) -> Result<VecValue> {
    if let ListElements::Int64(values) = &vector.elements {
        let (lo, hi) = normalize_slice_bounds(start, end, values.len())?;
        let source = &values[lo..hi];
        // The offset maps the full allowed interval to 0..=65535. OR
        // preserves any high bit, including for wrapped i64 extremes.
        if source.len() >= 256
            && source
                .iter()
                .fold(0_u64, |mask, &v| mask | (v as u64).wrapping_add(32768))
                <= u16::MAX as u64
        {
            check_int64_slice_limit(source.len())?;
            let mut copy = try_array_buffer(source.len(), "Array-containing Vec slice")?;
            copy.extend(
                source
                    .iter()
                    .map(|&v| crate::list_elements::PackedInt64(v as i16)),
            );
            return Ok(VecValue {
                element_type: vector.element_type.clone(),
                elements: ListElements::PackedInt64(copy.into()),
                str_view: Default::default(),
            });
        }
    }
    slice_vec_owned(vector, start, end)
}

fn check_int64_slice_limit(len: usize) -> Result<()> {
    crate::builtin_limit::check((len as u64).saturating_mul(size_of::<i64>() as u64))
}

pub fn slice_vec_owned(
    vector: &VecValue,
    start: Option<i128>,
    end: Option<i128>,
) -> Result<VecValue> {
    let (start, end) = normalize_slice_bounds(start, end, vector.elements.len())?;
    // Each form copies only the slice, so the cost follows its length and
    // not how far into the list it starts.
    fn copy_elements<T: Clone>(values: &[T]) -> Result<SharedVec<T>> {
        let mut copy = try_array_buffer(values.len(), "Array-containing Vec slice")?;
        copy.extend_from_slice(values);
        Ok(copy.into())
    }
    let elements = match &vector.elements {
        ListElements::Texts(texts) => ListElements::Texts(copy_elements(&texts[start..end])?),
        ListElements::Values(values) => {
            let mut elements = try_array_buffer(end - start, "Array-containing Vec slice")?;
            for value in &values[start..end] {
                elements.push(try_clone_array_containing_value(value)?);
            }
            ListElements::from(elements)
        }
        ListElements::Boxes(boxes) => {
            let mut elements = try_array_buffer(end - start, "Array-containing Vec slice")?;
            for element in &boxes[start..end] {
                elements.push(try_clone_array_containing_value(element.value())?);
            }
            ListElements::from(elements)
        }
        ListElements::Int64(values) => ListElements::Int64(copy_elements(&values[start..end])?),
        ListElements::PackedInt64(values) => {
            check_int64_slice_limit(end - start)?;
            ListElements::PackedInt64(copy_elements(&values[start..end])?)
        }
        ListElements::Float64(values) => ListElements::Float64(copy_elements(&values[start..end])?),
        ListElements::Float32(values) => ListElements::Float32(copy_elements(&values[start..end])?),
        ListElements::Bool(values) => ListElements::Bool(copy_elements(&values[start..end])?),
        ListElements::Typed(typed) => ListElements::Typed(Box::new(typed.slice(start, end))),
        ListElements::Instances(_) => {
            let mut elements = try_array_buffer(end - start, "Array-containing Vec slice")?;
            elements.extend(
                vector
                    .elements
                    .iter()
                    .skip(start)
                    .take(end - start)
                    .map(Cow::into_owned),
            );
            ListElements::from(elements)
        }
        ListElements::Int8(values) => ListElements::Int8(copy_elements(&values[start..end])?),
        ListElements::Int16(values) => ListElements::Int16(copy_elements(&values[start..end])?),
        ListElements::Int32(values) => ListElements::Int32(copy_elements(&values[start..end])?),
        ListElements::Uint8(values) => ListElements::Uint8(copy_elements(&values[start..end])?),
        ListElements::Uint16(values) => ListElements::Uint16(copy_elements(&values[start..end])?),
        ListElements::Uint32(values) => ListElements::Uint32(copy_elements(&values[start..end])?),
        ListElements::Uint64(values) => ListElements::Uint64(copy_elements(&values[start..end])?),
    };
    Ok(VecValue {
        element_type: vector.element_type.clone(),
        elements,
        str_view: Default::default(),
    })
}

/// The private span operations, in the order of the direct backend's
/// opcodes.
pub const SPAN_OPERATIONS: [&str; 10] = [
    "__span_start",
    "__span_stop",
    "__span_index",
    "__span_contains",
    "__span_find",
    "__span_count",
    "__span_eq",
    "__span_extract",
    "__span_restore",
    "__span_fill",
];

/// The checked `(start, len)` of a span range over a list of `list_len`
/// elements. Every span operation validates its range against the list it
/// runs on, so a range never reaches past its base (ADR-0061, B2).
fn checked_span_range(list_len: usize, start: i128, len: i128) -> Result<(usize, usize)> {
    let fits = start >= 0
        && len >= 0
        && start
            .checked_add(len)
            .is_some_and(|stop| stop <= list_len as i128);
    if !fits {
        return Err(Diagnostic::coded(
            "AU4003",
            format!("span range starting at `{start}` with length `{len}` is out of bounds for length `{list_len}`"),
        ));
    }
    Ok((start as usize, len as usize))
}

/// Normalizes slice endpoints inside an outer range and returns the
/// absolute start (`stop == false`) or the absolute stop of the result.
pub fn span_bound(
    list_len: usize,
    outer_start: i128,
    outer_len: i128,
    start: Option<i128>,
    end: Option<i128>,
    stop: bool,
) -> Result<i128> {
    let (outer_start, outer_len) = checked_span_range(list_len, outer_start, outer_len)?;
    let (start, end) = normalize_slice_bounds(start, end, outer_len)?;
    Ok((outer_start + if stop { end } else { start }) as i128)
}

/// The absolute position of span element `index`, with one negative
/// normalization and no clamping.
pub fn span_index(list_len: usize, start: i128, len: i128, index: i128) -> Result<i128> {
    let (start, len) = checked_span_range(list_len, start, len)?;
    let normalized = if index < 0 {
        index + len as i128
    } else {
        index
    };
    if !(0..len as i128).contains(&normalized) {
        return Err(Diagnostic::coded(
            "AU4003",
            format!("span index `{index}` is out of bounds for length `{len}`"),
        ));
    }
    Ok(start as i128 + normalized)
}

/// The elements a span range covers.
pub fn span_elements(vector: &VecValue, start: i128, len: i128) -> Result<Cow<'_, [Value]>> {
    let (start, len) = checked_span_range(vector.elements.len(), start, len)?;
    Ok(match vector.elements.as_values() {
        Some(values) => Cow::Borrowed(&values[start..start + len]),
        None => Cow::Owned(
            vector
                .elements
                .iter()
                .skip(start)
                .take(len)
                .map(Cow::into_owned)
                .collect(),
        ),
    })
}

/// `value in span`, `span.index(value)`, and `span.count(value)`.
pub fn span_search(elements: &[Value], needle: &Value, field: &str) -> Result<Value> {
    match field {
        "__span_contains" => Ok(Value::Bool(
            elements.iter().any(|candidate| candidate == needle),
        )),
        "__span_count" => Ok(Value::Int(IntegerValue::from_literal(
            elements
                .iter()
                .filter(|candidate| *candidate == needle)
                .count() as u128,
        ))),
        _ => elements
            .iter()
            .position(|candidate| candidate == needle)
            .map(|index| Value::Int(IntegerValue::from_literal(index as u128)))
            .ok_or_else(|| {
                Diagnostic::coded("AU4008", "collection value was not found")
                    .with_help("check `value in values` before searching when absence is expected")
            }),
    }
}

/// Takes a span range out of its base for a length-preserving list
/// operation; `span_restore` puts it back.
pub fn span_extract(vector: &mut VecValue, start: i128, len: i128) -> Result<VecValue> {
    let (start, len) = checked_span_range(vector.elements.len(), start, len)?;
    Ok(VecValue {
        element_type: vector.element_type.clone(),
        elements: vector.elements.take_range(start, start + len),
        str_view: Default::default(),
    })
}

pub fn span_restore(vector: &mut VecValue, start: i128, values: VecValue) -> Result<()> {
    checked_span_range(vector.elements.len(), start, 0)?;
    let start = start as usize;
    vector.elements.insert_all(start, values.elements);
    Ok(())
}

pub fn span_fill(vector: &mut VecValue, start: i128, len: i128, value: &Value) -> Result<()> {
    let (start, len) = checked_span_range(vector.elements.len(), start, len)?;
    for index in start..start + len {
        vector.elements.replace(index, value.clone());
    }
    Ok(())
}

/// The `str` slice `text[start:end]`. ASCII text, whose endpoints are
/// byte positions, is sliced without reading its bytes.
pub fn slice_text(text: &Text, start: Option<i128>, end: Option<i128>) -> Result<Text> {
    if text.is_ascii() {
        let (start, end) = normalize_slice_bounds(start, end, text.len())?;
        return Ok(text.slice(start..end));
    }
    let range = string_slice_byte_range(text, start, end)?;
    Ok(text.slice(range))
}

/// The first position and the count of positions that the stepped slice
/// `[start:end:step]` selects from a sequence of `len` elements.
///
/// A positive step takes the one-colon slice `[start:end]`, with its
/// defaults and checks, and every `step`-th position of it from its start.
/// A negative step walks down from `start` to just above `end`: an omitted
/// `start` is the last position, an omitted `end` lies before the first,
/// and a written endpoint is normalized once, as in a one-colon slice.
pub fn stepped_slice_positions(
    start: Option<i128>,
    end: Option<i128>,
    step: i128,
    len: usize,
) -> Result<(usize, usize)> {
    if step == 0 {
        return Err(Diagnostic::coded("AU4003", "slice step cannot be zero"));
    }
    if step > 0 {
        let (start, end) = normalize_slice_bounds(start, end, len)?;
        // `step` fits in i64, so it fits in u128 and the count fits `len`.
        let count = ((end - start) as u128).div_ceil(step as u128) as usize;
        return Ok((start, count));
    }
    // Every supported Rust pointer width fits losslessly in i128.
    let len = len as i128;
    let normalize = |position: i128| {
        if position < 0 {
            position + len
        } else {
            position
        }
    };
    let first = start.map(normalize).unwrap_or(len - 1);
    let last = end.map(normalize).unwrap_or(-1);
    if first == last && (-1..=len).contains(&first) {
        return Ok((0, 0));
    }
    if last > first {
        return Err(Diagnostic::coded(
            "AU4003",
            format!("slice end `{last}` is greater than slice start `{first}` for a negative step"),
        ));
    }
    if first >= len || last < -1 {
        return Err(Diagnostic::coded(
            "AU4003",
            format!("a negative-step slice from `{first}` down to `{last}` is outside `0..{len}`"),
        ));
    }
    // `last < first`, so the walk takes at least one position.
    let count = (first - last).unsigned_abs().div_ceil(step.unsigned_abs()) as usize;
    Ok((first as usize, count))
}

/// The positions a stepped slice selects, as the inclusive range of the
/// one-colon slice that covers them: `(low, high)` with `high` exclusive.
fn stepped_slice_cover(first: usize, count: usize, step: i128) -> (usize, usize) {
    if count == 0 {
        return (0, 0);
    }
    // The last selected position is inside the sequence, so the distance
    // to it fits usize.
    let span = (count - 1) * step.unsigned_abs() as usize;
    if step > 0 {
        (first, first + span + 1)
    } else {
        (first - span, first + 1)
    }
}

/// `list[start:end:step]`: a fresh owned list of the selected elements, in
/// the order the step walks them.
pub fn slice_vec_owned_step(
    vector: &VecValue,
    start: Option<i128>,
    end: Option<i128>,
    step: i128,
) -> Result<VecValue> {
    let (first, count) = stepped_slice_positions(start, end, step, vector.elements.len())?;
    let (low, high) = stepped_slice_cover(first, count, step);
    let mut slice = slice_vec_owned(vector, Some(low as i128), Some(high as i128))?;
    if step < 0 {
        slice.elements.reverse();
    }
    let stride = step.unsigned_abs();
    if stride > 1 && count > 1 {
        // `count > 1` means the stride fits inside the sequence.
        slice.elements.keep_every(stride as usize);
    }
    Ok(slice)
}

/// `str[start:end:step]`: positions count Unicode scalar values, as in a
/// one-colon `str` slice.
pub fn slice_text_step(
    text: &Text,
    start: Option<i128>,
    end: Option<i128>,
    step: i128,
) -> Result<Text> {
    if step == 1 {
        return slice_text(text, start, end);
    }
    let pick = |len: usize| -> Result<Vec<usize>> {
        let (first, count) = stepped_slice_positions(start, end, step, len)?;
        let stride = step.unsigned_abs() as usize;
        Ok((0..count)
            .map(|index| {
                if step > 0 {
                    first + index * stride
                } else {
                    first - index * stride
                }
            })
            .collect())
    };
    if text.is_ascii() {
        let bytes = text.as_bytes();
        let picked = pick(bytes.len())?
            .into_iter()
            .map(|position| bytes[position] as char)
            .collect::<String>();
        return Ok(Text::from(picked));
    }
    let scalars = text.chars().collect::<Vec<_>>();
    let picked = pick(scalars.len())?
        .into_iter()
        .map(|position| scalars[position])
        .collect::<String>();
    Ok(Text::from(picked))
}

pub fn slice_string_owned(text: &str, start: Option<i128>, end: Option<i128>) -> Result<String> {
    let range = string_slice_byte_range(text, start, end)?;
    Ok(text[range].to_owned())
}

/// The bytes of `text` that the `str` slice `text[start:end]` covers.
/// Endpoints count Unicode scalar values. Where the text up to them is
/// ASCII, each scalar is one byte, so the endpoints are byte positions and
/// no character is decoded.
pub fn string_slice_byte_range(
    text: &str,
    start: Option<i128>,
    end: Option<i128>,
) -> Result<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    // Non-negative endpoints short of the end need only the text before the
    // end: when it is ASCII, the text holds at least that many scalars. Any
    // other endpoint counts from the true end, which needs the whole text.
    let prefix = match (start, end) {
        (None | Some(0..), Some(end @ 0..)) => {
            usize::try_from(end).ok().filter(|end| *end < bytes.len())
        }
        _ => None,
    };
    match prefix {
        Some(end) if bytes[..end].is_ascii() => {
            let start = start.unwrap_or(0);
            if start <= end as i128 {
                return Ok(start as usize..end);
            }
        }
        None if bytes.is_ascii() => {
            let (start, end) = normalize_slice_bounds(start, end, bytes.len())?;
            return Ok(start..end);
        }
        _ => {}
    }
    let scalar_len = text.chars().count();
    let (start, end) = normalize_slice_bounds(start, end, scalar_len)?;
    // One pass finds both byte offsets. The end of the text is the offset
    // of the position one past the last scalar.
    let mut offsets = text
        .char_indices()
        .map(|(offset, _)| offset)
        .chain(std::iter::once(bytes.len()));
    let first = offsets
        .nth(start)
        .expect("start is at most the scalar count");
    let last = match end - start {
        0 => first,
        len => offsets
            .nth(len - 1)
            .expect("end is at most the scalar count"),
    };
    Ok(first..last)
}

/// Orders two tuples of one type lexicographically, as `<`, `<=`, `>`, and
/// `>=` do (ADR-0296). The first pair of elements that is not `==` decides,
/// through `compare`, which applies the operator to that pair. When every
/// pair is equal the result is `equal_result`: true for `<=` and `>=`,
/// false for `<` and `>`. `None` when `compare` finds a pair it cannot
/// order.
pub fn tuple_ordering(
    left: &[Value],
    right: &[Value],
    equal_result: bool,
    compare: &mut dyn FnMut(&Value, &Value) -> Option<bool>,
) -> Option<bool> {
    if left.len() != right.len() {
        return None;
    }
    for (left, right) in left.iter().zip(right) {
        if left != right {
            return compare(left, right);
        }
    }
    Some(equal_result)
}

#[derive(Clone, Debug)]
pub struct TupleValue {
    pub element_types: TupleTypes,
    pub elements: Vec<Value>,
}

impl PartialEq for TupleValue {
    fn eq(&self, other: &Self) -> bool {
        self.elements == other.elements
    }
}

enum ArrayCloneCleanupFrame {
    Values(std::vec::IntoIter<Value>),
    Map {
        entries: std::vec::IntoIter<(Value, Value)>,
        pending_value: Option<Value>,
    },
    Fields(std::collections::btree_map::IntoValues<String, Value>),
}

impl ArrayCloneCleanupFrame {
    fn next_value(&mut self) -> Option<Value> {
        match self {
            Self::Values(values) => values.next(),
            Self::Map {
                entries,
                pending_value,
            } => {
                if let Some(value) = pending_value.take() {
                    return Some(value);
                }
                let (key, value) = entries.next()?;
                *pending_value = Some(value);
                Some(key)
            }
            Self::Fields(fields) => fields.next(),
        }
    }
}

fn drop_array_containing_value_iteratively(value: Value, frames: &mut Vec<ArrayCloneCleanupFrame>) {
    assert!(
        frames.is_empty(),
        "Array clone cleanup frames must be reusable between owned roots"
    );
    let mut next = Some(value);
    loop {
        if let Some(value) = next.take() {
            let frame = match value {
                Value::Tuple(TupleValue { elements, .. }) => {
                    Some(ArrayCloneCleanupFrame::Values(elements.into_iter()))
                }
                // Shared storage only drops a handle, so it is not walked.
                Value::Vec(VecValue { elements, .. }) if elements.is_shared() => None,
                Value::Vec(VecValue { elements, .. }) => Some(ArrayCloneCleanupFrame::Values(
                    elements.into_vec().into_iter(),
                )),
                Value::Set(SetValue { elements, .. }) if elements.is_shared() => None,
                Value::Map(MapValue { entries, .. }) if entries.is_shared() => None,
                Value::Set(SetValue { elements, .. }) => {
                    Some(ArrayCloneCleanupFrame::Values(elements.into_iter()))
                }
                Value::Map(MapValue { entries, .. }) => Some(ArrayCloneCleanupFrame::Map {
                    entries: entries.into_iter(),
                    pending_value: None,
                }),
                // A class laid out in place is not recursive, so it drops
                // its fields itself.
                Value::Instance(InstanceValue {
                    fields: InstanceFields::Typed(_),
                    ..
                }) => None,
                Value::Instance(InstanceValue {
                    fields: InstanceFields::Map(fields),
                    ..
                }) => Some(ArrayCloneCleanupFrame::Fields(fields.into_values())),
                // A variant laid out in its enum's layout drops its payloads
                // itself.
                Value::EnumVariant(EnumVariantValue {
                    payloads: VariantPayloads::Typed(_) | VariantPayloads::Json(_),
                    ..
                }) => None,
                Value::EnumVariant(EnumVariantValue { payloads, .. }) => Some(
                    ArrayCloneCleanupFrame::Values(payloads.into_vec().into_iter()),
                ),
                Value::Union(union) => {
                    let union = *union;
                    Some(ArrayCloneCleanupFrame::Values(
                        vec![union.payload.into_value()].into_iter(),
                    ))
                }
                _ => None,
            };
            if let Some(mut frame) = frame {
                next = frame.next_value();
                if next.is_some() {
                    assert!(
                        frames.len() < frames.capacity(),
                        "Array clone cleanup depth must be reserved before traversal"
                    );
                    frames.push(frame);
                }
            }
        } else {
            let Some(frame) = frames.last_mut() else {
                return;
            };
            next = frame.next_value();
            if next.is_none() {
                frames.pop();
            }
        }
    }
}

/// Whether `value` is a `list`, `dict`, or `set`, which shares its storage on
/// clone, whatever it holds: the first write through either copies it. The
/// clone takes constant time, allocates nothing for the elements, and never
/// recurses. An `Array` in a shared collection takes storage of its own when
/// it is first written, and reports a failure to allocate it then.
fn shares_collection_storage(value: &Value) -> bool {
    matches!(value, Value::Map(_) | Value::Set(_) | Value::Vec(_))
}

pub(crate) fn is_clone_leaf(value: &Value) -> bool {
    matches!(
        value,
        Value::Int(_)
            | Value::Float(_)
            | Value::Bool(_)
            | Value::Unit
            | Value::String(_)
            | Value::Duration(_)
            | Value::Instance(InstanceValue {
                fields: InstanceFields::Recovered(_) | InstanceFields::Hooked(_),
                ..
            })
    )
}

/// The value of the next payload box of `typed` from `next_index` on that
/// is not moved out, with `next_index` moved past it.
fn next_payload_box<'a>(typed: &'a TypedPayloads, next_index: &mut usize) -> Option<&'a Value> {
    while *next_index < typed.len() {
        let index = *next_index;
        *next_index += 1;
        if let Some(boxed) = typed.payload_box(index) {
            return Some(boxed.value());
        }
    }
    None
}

/// A copy of `variant`, kept in its layout as `typed` is, whose payload
/// boxes hold `boxes`.
fn copied_typed_variant(
    variant: &EnumVariantValue,
    typed: &TypedPayloads,
    boxes: Vec<Value>,
) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: variant.enum_name.clone(),
        variant_name: variant.variant_name.clone(),
        payloads: VariantPayloads::Typed(typed.copy_with_boxes(boxes.into_iter())),
    })
}

pub fn try_clone_array_containing_value(value: &Value) -> Result<Value> {
    // Leaves have no children to visit, so skip the frame machinery. An enum
    // variant whose payloads are all leaves, such as `json.Value.Int(3)`,
    // clones the same way, and so does a tuple of such values, such as the
    // `(str, json.Value)` pairs of `items()`.
    fn is_flat_clone(value: &Value) -> bool {
        match value {
            Value::EnumVariant(variant) => variant.payloads.copy_flat(is_clone_leaf),
            value => is_clone_leaf(value),
        }
    }
    match value {
        // The most common element, a `str`, copies its text.
        Value::String(text) => return Ok(Value::String(text.clone())),
        // A variant kept in its layout copies its block, and each payload
        // box it copies shares its collection's storage.
        Value::EnumVariant(EnumVariantValue {
            payloads: VariantPayloads::Typed(typed),
            ..
        }) if typed.boxed_payloads_all(|payload| {
            is_clone_leaf(payload) || shares_collection_storage(payload)
        }) =>
        {
            return Ok(value.clone());
        }
        Value::Tuple(tuple) if tuple.elements.iter().all(is_flat_clone) => return Ok(value.clone()),
        // A union of a leaf, such as an absent `Duration | None` field,
        // copies as its union frame would rebuild it.
        Value::Union(union) if is_flat_clone(&union.payload) => {
            return Ok(shared_union_value(
                union.union_type.clone(),
                union.member_index,
                union.payload.clone(),
            ));
        }
        value if is_flat_clone(value) => return Ok(value.clone()),
        // A function value shares its record and its environment, and a
        // queue, a task or a `sync` handle the state it names.
        Value::Function(_) | Value::Sync(_) | Value::Channel(_) | Value::Task(_) => {
            return Ok(value.clone())
        }
        // A variant that carries only leaves and shared collections, such
        // as `json.Value.Object(fields)`, copies its payload list and shares
        // the collections' storage.
        Value::EnumVariant(EnumVariantValue {
            payloads: VariantPayloads::Values(payloads),
            ..
        }) if payloads
            .iter()
            .all(|payload| is_clone_leaf(payload) || shares_collection_storage(payload)) =>
        {
            return Ok(value.clone());
        }
        // An instance kept in its layout copies its block, and its field
        // boxes copy their values.
        Value::Instance(instance) if instance.fields.typed().is_some() => {
            representation_stats::note_cloned_elements(instance.fields.len());
            return Ok(value.clone());
        }
        _ => {}
    }
    if shares_collection_storage(value) {
        return Ok(value.clone());
    }
    enum CloneFrame<'a> {
        Tuple {
            tuple: &'a TupleValue,
            next_index: usize,
            element_types: TupleTypes,
            elements: Vec<Value>,
        },
        Instance {
            instance: &'a InstanceValue,
            remaining: std::collections::btree_map::Iter<'a, String, Value>,
            fields: BTreeMap<String, Value>,
            pending_name: String,
        },
        EnumVariant {
            variant: &'a EnumVariantValue,
            next_index: usize,
            payloads: Vec<Value>,
        },
        /// A variant kept in its enum's layout, whose payload boxes are
        /// copied one at a time: `boxes` holds the copies so far.
        TypedVariant {
            variant: &'a EnumVariantValue,
            typed: &'a TypedPayloads,
            next_index: usize,
            boxes: Vec<Value>,
        },
        /// A union's single active payload (an optional link such as
        /// `next: indirect Node | None` nests through this frame).
        Union { union: &'a UnionValue },
    }

    fn drop_frame_values(frame: CloneFrame<'_>, cleanup_frames: &mut Vec<ArrayCloneCleanupFrame>) {
        match frame {
            CloneFrame::Tuple { elements, .. }
            | CloneFrame::EnumVariant {
                payloads: elements, ..
            }
            | CloneFrame::TypedVariant {
                boxes: elements, ..
            } => {
                for value in elements {
                    drop_array_containing_value_iteratively(value, cleanup_frames);
                }
            }
            CloneFrame::Instance { fields, .. } => {
                for value in fields.into_values() {
                    drop_array_containing_value_iteratively(value, cleanup_frames);
                }
            }
            CloneFrame::Union { .. } => {}
        }
    }

    struct CloneState<'a> {
        frames: Vec<CloneFrame<'a>>,
        cleanup_frames: Vec<ArrayCloneCleanupFrame>,
        pending_frame: Option<CloneFrame<'a>>,
        completed: Option<Value>,
    }

    impl<'a> CloneState<'a> {
        fn push_frame(&mut self, frame: CloneFrame<'a>) -> Result<()> {
            debug_assert!(self.pending_frame.is_none());
            self.pending_frame = Some(frame);
            let required_depth = self.frames.len().saturating_add(1);
            if self.cleanup_frames.capacity() < required_depth {
                self.cleanup_frames
                    .try_reserve(required_depth - self.cleanup_frames.len())
                    .map_err(|_| {
                        array_allocation_error(
                            "Array-containing value clone cleanup traversal",
                            required_depth,
                        )
                    })?;
            }
            if self.frames.capacity() < required_depth {
                self.frames.try_reserve(1).map_err(|_| {
                    array_allocation_error("Array-containing value clone traversal", required_depth)
                })?;
            }
            self.frames.push(
                self.pending_frame
                    .take()
                    .expect("a reserved clone frame remains pending"),
            );
            Ok(())
        }
    }

    impl Drop for CloneState<'_> {
        fn drop(&mut self) {
            if let Some(value) = self.completed.take() {
                drop_array_containing_value_iteratively(value, &mut self.cleanup_frames);
            }
            if let Some(frame) = self.pending_frame.take() {
                drop_frame_values(frame, &mut self.cleanup_frames);
            }
            while let Some(frame) = self.frames.pop() {
                drop_frame_values(frame, &mut self.cleanup_frames);
            }
            debug_assert!(self.cleanup_frames.is_empty());
        }
    }

    let mut state = CloneState {
        frames: Vec::new(),
        cleanup_frames: Vec::new(),
        pending_frame: None,
        completed: None,
    };
    let mut next = Some(value);

    loop {
        if let Some(value) = next.take() {
            state.completed = match value {
                // A collection shares its storage, whatever it holds.
                Value::Vec(_) | Value::Map(_) | Value::Set(_) => Some(value.clone()),
                Value::Array(array) => Some(Value::Array(array.try_clone()?)),
                Value::Tuple(tuple) => {
                    let element_types = tuple.element_types.clone();
                    let elements =
                        try_array_buffer(tuple.elements.len(), "Array-containing tuple copy")?;
                    if tuple.elements.is_empty() {
                        Some(Value::Tuple(TupleValue {
                            element_types,
                            elements,
                        }))
                    } else {
                        state.push_frame(CloneFrame::Tuple {
                            tuple,
                            next_index: 1,
                            element_types,
                            elements,
                        })?;
                        next = Some(&tuple.elements[0]);
                        None
                    }
                }
                Value::Instance(instance)
                    if matches!(
                        instance.fields,
                        InstanceFields::Recovered(_) | InstanceFields::Hooked(_)
                    ) =>
                {
                    Some(Value::Instance(instance.clone()))
                }
                // An instance kept in its layout copies its block, as it
                // does at the top.
                Value::Instance(instance) if instance.fields.typed().is_some() => {
                    representation_stats::note_cloned_elements(instance.fields.len());
                    Some(value.clone())
                }
                Value::Instance(instance) => {
                    representation_stats::note_cloned_elements(instance.fields.len());
                    let mut remaining = instance.fields.map().iter();
                    if let Some((name, field_value)) = remaining.next() {
                        state.push_frame(CloneFrame::Instance {
                            instance,
                            remaining,
                            fields: BTreeMap::new(),
                            pending_name: name.clone(),
                        })?;
                        next = Some(field_value);
                        None
                    } else {
                        Some(Value::Instance(InstanceValue {
                            class_name: instance.class_name.clone(),
                            fields: InstanceFields::default(),
                        }))
                    }
                }
                // A variant that lies in a tape shares it.
                Value::EnumVariant(EnumVariantValue {
                    payloads: VariantPayloads::Json(_),
                    ..
                }) => Some(value.clone()),
                // A variant kept in its layout copies its payloads held in
                // place as bytes, and walks its payload boxes, so a deep
                // recursive enum is copied without recursion.
                Value::EnumVariant(variant) if variant.payloads.typed().is_some() => {
                    representation_stats::note_cloned_elements(variant.payloads.len());
                    let typed = variant.payloads.typed().expect("checked to be typed");
                    let mut next_index = 0;
                    if typed.boxed_payloads_all(is_clone_leaf) {
                        // Payloads that are all leaves copy without a walk.
                        Some(value.clone())
                    } else {
                        let payload = next_payload_box(typed, &mut next_index)
                            .expect("a payload that is not a leaf is held in a box");
                        state.push_frame(CloneFrame::TypedVariant {
                            variant,
                            typed,
                            next_index,
                            boxes: Vec::new(),
                        })?;
                        next = Some(payload);
                        None
                    }
                }
                Value::EnumVariant(variant) => {
                    let payloads = try_array_buffer(
                        variant.payloads.len(),
                        "Array-containing enum payload copy",
                    )?;
                    if variant.payloads.is_empty() {
                        Some(Value::EnumVariant(EnumVariantValue {
                            enum_name: variant.enum_name.clone(),
                            variant_name: variant.variant_name.clone(),
                            payloads: payloads.into(),
                        }))
                    } else {
                        state.push_frame(CloneFrame::EnumVariant {
                            variant,
                            next_index: 1,
                            payloads,
                        })?;
                        next = Some(&variant.payloads.values()[0]);
                        None
                    }
                }
                Value::Union(union) => {
                    state.push_frame(CloneFrame::Union { union })?;
                    next = Some(&union.payload);
                    None
                }
                value => Some(value.clone()),
            };
        } else {
            let frame = state
                .frames
                .pop()
                .expect("an incomplete Array-containing value clone has a parent frame");
            let cloned = state
                .completed
                .take()
                .expect("an Array-containing value clone frame receives one completed child");
            match frame {
                CloneFrame::Tuple {
                    tuple,
                    mut next_index,
                    element_types,
                    mut elements,
                } => {
                    elements.push(cloned);
                    if let Some(element) = tuple.elements.get(next_index) {
                        next_index += 1;
                        state.push_frame(CloneFrame::Tuple {
                            tuple,
                            next_index,
                            element_types,
                            elements,
                        })?;
                        next = Some(element);
                    } else {
                        state.completed = Some(Value::Tuple(TupleValue {
                            element_types,
                            elements,
                        }));
                    }
                }
                CloneFrame::Instance {
                    instance,
                    mut remaining,
                    mut fields,
                    pending_name,
                } => {
                    fields.insert(pending_name, cloned);
                    if let Some((name, field_value)) = remaining.next() {
                        state.push_frame(CloneFrame::Instance {
                            instance,
                            remaining,
                            fields,
                            pending_name: name.clone(),
                        })?;
                        next = Some(field_value);
                    } else {
                        state.completed = Some(Value::Instance(InstanceValue {
                            class_name: instance.class_name.clone(),
                            fields: fields.into(),
                        }));
                    }
                }
                CloneFrame::TypedVariant {
                    variant,
                    typed,
                    mut next_index,
                    mut boxes,
                } => {
                    boxes.push(cloned);
                    if let Some(payload) = next_payload_box(typed, &mut next_index) {
                        state.push_frame(CloneFrame::TypedVariant {
                            variant,
                            typed,
                            next_index,
                            boxes,
                        })?;
                        next = Some(payload);
                    } else {
                        state.completed = Some(copied_typed_variant(variant, typed, boxes));
                    }
                }
                CloneFrame::EnumVariant {
                    variant,
                    mut next_index,
                    mut payloads,
                } => {
                    payloads.push(cloned);
                    if let Some(payload) = variant.payloads.values().get(next_index) {
                        next_index += 1;
                        state.push_frame(CloneFrame::EnumVariant {
                            variant,
                            next_index,
                            payloads,
                        })?;
                        next = Some(payload);
                    } else {
                        state.completed = Some(Value::EnumVariant(EnumVariantValue {
                            enum_name: variant.enum_name.clone(),
                            variant_name: variant.variant_name.clone(),
                            payloads: payloads.into(),
                        }));
                    }
                }
                CloneFrame::Union { union } => {
                    state.completed = Some(shared_union_value(
                        union.union_type.clone(),
                        union.member_index,
                        cloned,
                    ));
                }
            }
        }

        if next.is_none() && state.frames.is_empty() {
            return Ok(state
                .completed
                .take()
                .expect("an Array-containing value clone completes before its frame stack"));
        }
    }
}

#[derive(Clone, Debug)]
pub struct SetValue {
    pub element_type: SharedType,
    pub elements: SetElements,
}

#[derive(Clone, Debug)]
pub struct MapValue {
    pub key_type: SharedType,
    pub value_type: SharedType,
    pub entries: DictEntries,
}

/// A [`Type`] that copies of a value share instead of copying: a `dict`'s
/// key and value types. Copying one takes a count, not an allocation, and
/// keeps [`MapValue`], and so every [`Value`], small. It reads, compares,
/// and prints as the type it holds.
#[derive(Clone)]
pub struct SharedType(Arc<Type>);

impl SharedType {
    /// `Type::named(name)`, which for a common name, such as `str` or
    /// `json.Value`, allocates nothing.
    pub fn named(name: &str) -> Self {
        Self::common(name).unwrap_or_else(|| Self(Arc::new(Type::named(name))))
    }

    /// The one shared copy of a type without arguments that most `dict`s
    /// have.
    fn common(name: &str) -> Option<Self> {
        static COMMON: OnceLock<[(&'static str, SharedType); 5]> = OnceLock::new();
        let common = COMMON.get_or_init(|| {
            ["str", "json.Value", "int64", "Unknown", "float64"]
                .map(|name| (name, SharedType(Arc::new(Type::named(name)))))
        });
        common
            .iter()
            .find(|(common, _)| *common == name)
            .map(|(_, shared)| shared.clone())
    }
}

impl From<Type> for SharedType {
    fn from(ty: Type) -> Self {
        match &ty {
            Type::Named(name, args) if args.is_empty() => Self::common(name),
            _ => None,
        }
        .unwrap_or_else(|| Self(Arc::new(ty)))
    }
}

impl std::ops::Deref for SharedType {
    type Target = Type;

    fn deref(&self) -> &Type {
        &self.0
    }
}

impl AsRef<Type> for SharedType {
    fn as_ref(&self) -> &Type {
        &self.0
    }
}

impl fmt::Display for SharedType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&*self.0, formatter)
    }
}

impl fmt::Debug for SharedType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, formatter)
    }
}

impl PartialEq for SharedType {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || *self.0 == *other.0
    }
}

impl Eq for SharedType {}

impl PartialEq<Type> for SharedType {
    fn eq(&self, other: &Type) -> bool {
        *self.0 == *other
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RangeValue {
    pub start: i128,
    pub end: i128,
    /// Never zero: `range(...)` stops the program on a zero step.
    pub step: i128,
}

impl RangeValue {
    /// Whether `start` is still before `end` in the direction of `step`.
    pub fn has_next(&self) -> bool {
        if self.step > 0 {
            self.start < self.end
        } else {
            self.start > self.end
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModuleNamespaceValue {
    pub path: String,
}

#[derive(Clone)]
pub struct RngValue {
    inner: Arc<Mutex<DeterministicRng>>,
}

impl RngValue {
    pub fn from_seed(seed: i64) -> Self {
        Self {
            inner: Arc::new(Mutex::new(DeterministicRng::from_seed(seed))),
        }
    }

    pub fn next_int(&self, lo: i64, hi: i64) -> std::result::Result<i64, InvalidRandomRange> {
        lock_mutex(&self.inner).next_int(lo, hi)
    }

    pub fn next_float(&self) -> f64 {
        lock_mutex(&self.inner).next_float()
    }

    pub fn shuffle(&self, values: &mut ListElements) {
        values.shuffle(&mut lock_mutex(&self.inner));
    }
}

#[derive(Clone)]
pub struct ChannelValue {
    inner: Arc<ChannelState>,
}

/// The type name a channel or a task was last tagged with. Generated code
/// tags every copy of a handle, and most often with the name it has, which
/// the word of a static name answers without the lock.
#[derive(Default)]
struct HeldTypeName {
    /// The word of `name` when that is static text, or 0.
    word: AtomicUsize,
    name: Mutex<Option<RuntimeName>>,
}

impl HeldTypeName {
    fn get(&self) -> Option<String> {
        lock_mutex(&self.name).as_ref().map(RuntimeName::to_string)
    }

    fn is(&self, name: &RuntimeName) -> bool {
        name.is_static() && self.word.load(Ordering::Acquire) == name.0.get()
    }

    fn set(&self, name: &RuntimeName) {
        if self.is(name) {
            return;
        }
        let mut held = lock_mutex(&self.name);
        *held = Some(name.clone());
        let word = if name.is_static() { name.0.get() } else { 0 };
        self.word.store(word, Ordering::Release);
    }
}

struct ChannelState {
    state: Mutex<ChannelInner>,
    /// How many values `state` holds, with [`CHANNEL_CLOSED`] added once
    /// the channel is closed. It is written under the lock and read without
    /// it, as a hint: a receive that reads zero finds nothing now, and one
    /// that reads more takes the lock to be sure.
    fill: AtomicUsize,
    producer_tasks: Mutex<WeakTaskRegistry>,
    task_handles: Mutex<WeakTaskRegistry>,
    sender_tasks: Mutex<WeakTaskRegistry>,
    receiver_tasks: Mutex<WeakTaskRegistry>,
    /// The task that made the last receive, and how many receives in a
    /// row it made. See [`yield_after_receive`].
    last_receiver: AtomicU64,
    receiver_streak: AtomicU32,
    /// How many waits `recv_reactor_subscribers` holds. A wait subscribes,
    /// and then looks at `state` once more under its lock, so a send or a
    /// close that changed `state` before that look needs no wake, and one
    /// that changed it after the look sees the count.
    recv_waits: AtomicUsize,
    recv_reactor_subscribers: Mutex<IdHashMap<ReactorSubscriptionKey, ReactorRecvSubscription>>,
    send_reactor_subscribers: Mutex<IdHashMap<ReactorSubscriptionKey, ReactorSubscription>>,
    runtime_type_name: HeldTypeName,
    /// A pool thread, not a task, sends this channel's one value: the result
    /// of a blocking-I/O, protocol, or codec job. A task waiting on it is
    /// never stuck, since the job always finishes and sends or closes.
    host_completion: bool,
}

/// The bit of [`ChannelState::fill`] that says the channel is closed.
const CHANNEL_CLOSED: usize = 1 << (usize::BITS - 1);

struct ChannelInner {
    queue: QueueItems,
    closed: bool,
    capacity: Option<usize>,
}

/// What a receive that does not wait took.
enum Taken<T> {
    Item(T),
    Closed,
    Empty,
}

/// What a send that does not wait did with its item.
enum Put<T> {
    Sent,
    Closed(T),
    Full(T),
}

/// An item as a receive takes it: its value, or `None` for one whose words
/// the receive wrote.
trait ReceivedItem {
    fn value(&self) -> Option<&Value>;
}

impl ReceivedItem for Value {
    fn value(&self) -> Option<&Value> {
        Some(self)
    }
}

impl ReceivedItem for Option<Value> {
    fn value(&self) -> Option<&Value> {
        self.as_ref()
    }
}

struct WeakTaskRegistry {
    tasks: IdHashMap<usize, Weak<TaskState>>,
    next_prune_at: usize,
}

impl WeakTaskRegistry {
    fn new() -> Self {
        Self {
            tasks: IdHashMap::default(),
            next_prune_at: 256,
        }
    }
}

#[derive(Clone)]
pub struct TaskValue {
    inner: Arc<TaskState>,
}

#[derive(Clone)]
pub struct TaskGroupValue {
    inner: Arc<TaskGroupState>,
}

#[derive(Clone)]
pub struct FileValue {
    inner: Arc<FileState>,
}

#[derive(Clone)]
pub struct TcpListenerValue {
    inner: Arc<TcpListenerState>,
}

#[derive(Clone)]
pub struct TcpStreamValue {
    inner: Arc<TcpStreamState>,
}

#[derive(Clone)]
pub struct UdpSocketValue {
    inner: Arc<UdpSocketState>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UdpDatagramValue {
    pub address: String,
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct HttpListenerValue {
    inner: Arc<HttpListenerState>,
}

#[derive(Clone)]
pub struct HttpExchangeValue {
    inner: Arc<HttpExchangeState>,
}

#[derive(Clone)]
pub struct WebSocketListenerValue {
    inner: Arc<WebSocketListenerState>,
}

#[derive(Clone)]
pub struct WebSocketValue {
    inner: Arc<WebSocketState>,
}

#[derive(Clone)]
pub struct ProcessChildValue {
    inner: Arc<ProcessChildState>,
}

#[derive(Clone)]
pub struct ProcessPipeValue {
    inner: Arc<ProcessPipeState>,
}

#[derive(Clone)]
pub struct ProcessCompletedValue {
    inner: Arc<ProcessCompletedState>,
}

#[derive(Clone)]
pub struct ProcessSupervisorValue {
    inner: Arc<ProcessSupervisorState>,
}

#[derive(Clone)]
pub struct UnixListenerValue {
    inner: Arc<UnixListenerState>,
}

#[derive(Clone)]
pub struct UnixStreamValue {
    inner: Arc<UnixStreamState>,
}

#[derive(Clone)]
pub struct TlsListenerValue {
    inner: Arc<TlsListenerState>,
}

#[derive(Clone)]
pub struct TlsStreamValue {
    inner: Arc<TlsStreamState>,
}

struct TaskState {
    handle: Mutex<TaskHandle>,
    /// Whether `handle` holds a result. It is set under the handle's lock,
    /// and the scheduler reads it each turn without the lock.
    completed: AtomicBool,
    lightweight: bool,
    result_is_repeatable: bool,
    result_observation_claimed: AtomicBool,
    waits_without_deadline: AtomicBool,
    current_wait: Mutex<Option<TaskWaitReachability>>,
    join_dependencies: Mutex<Option<Vec<Weak<TaskState>>>>,
    observed_failure: AtomicBool,
    completion_reactor_subscribers: Mutex<IdHashMap<ReactorSubscriptionKey, ReactorSubscription>>,
    group_failure_wake_flags: Mutex<GroupWakeFlags>,
    group_completion_wake_flags: Mutex<GroupWakeFlags>,
    runtime_type_name: HeldTypeName,
}

struct TaskGroupState {
    tasks: Mutex<Vec<TaskValue>>,
    cancel_flag: Arc<RuntimeWakeSignal>,
    failure_wake_flag: Arc<RuntimeWakeSignal>,
    completion_wake_flag: Arc<RuntimeWakeSignal>,
    parent_flags: Arc<[Arc<RuntimeWakeSignal>]>,
}

struct FileState {
    file: Mutex<Option<OpenFile>>,
    /// The file a buffering handle writes, when the host names it.
    identity: Option<FileIdentity>,
}

/// A file's device and inode, which tell whether two handles write the same
/// file.
type FileIdentity = (u64, u64);

#[cfg(unix)]
fn file_identity(file: &StdFile) -> Option<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    file.metadata()
        .ok()
        .map(|metadata| (metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn file_identity(_file: &StdFile) -> Option<FileIdentity> {
    None
}

/// Whether two buffering handles may write the same file. A handle whose
/// file the host does not name may share it with any other.
fn may_share_file(left: Option<FileIdentity>, right: Option<FileIdentity>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

/// Writes to an `fs.File` opened for writing collect in a buffer this big
/// before they reach the operating system, as in Python and Rust's
/// `BufWriter`. Each trip to the blocking pool costs tens of microseconds,
/// so writing small pieces one call at a time used to be dominated by it.
const FILE_WRITE_BUFFER_BYTES: usize = 64 * 1024;

struct OpenFile {
    file: StdFile,
    /// `false` for a handle opened for reading. Its writes go straight to
    /// the host, so they fail at once as they always did.
    buffered: bool,
    /// Bytes written since the last flush, in order.
    pending: Vec<u8>,
    /// Bytes read ahead of the program by `read_line` and `read_chunk`.
    read: FileReadBuffer,
}

/// A line or chunk read of an `fs.File` takes this many bytes from the
/// operating system at a time, so reading a file in small pieces costs one
/// trip to the blocking pool per buffer and not one per piece.
const FILE_READ_BUFFER_BYTES: usize = 64 * 1024;

/// The most lines one `read_lines` call returns.
pub const MAX_FILE_LINE_BATCH: usize = 1 << 20;

/// The bytes an `fs.File` has read from the host and not yet handed to the
/// program.
#[derive(Default)]
struct FileReadBuffer {
    /// The buffer. Its length is how much of it has ever been written, so
    /// a fill zeroes only the bytes it grows by.
    bytes: Vec<u8>,
    /// Where the unread bytes start.
    start: usize,
    /// Where the unread bytes end.
    end: usize,
    /// How many of the unread bytes hold no line feed, so a line that spans
    /// several fills is searched once.
    searched: usize,
    /// The bytes from `start` up to here are whole lines of UTF-8, so
    /// `take_lines` checks a buffer of lines once instead of line by line.
    valid_until: usize,
    /// How many bytes the next fill asks the host for. It starts at
    /// `FILE_READ_BUFFER_BYTES` and doubles with each fill up to
    /// `FILE_READ_BUFFER_MAX_BYTES`, because each fill of a file read from
    /// start to end is one trip to the blocking pool.
    fill_bytes: usize,
    /// Where a fill on the calling thread gets the file's bytes.
    fill_source: FillSource,
}

/// The buffer size above which an emptied read buffer gives its memory
/// back, so one very long line does not pin its size for the file's life.
const FILE_READ_BUFFER_KEEP_BYTES: usize = 2 * FILE_READ_BUFFER_MAX_BYTES;

/// The most bytes one fill of a read buffer asks the host for.
const FILE_READ_BUFFER_MAX_BYTES: usize = 1024 * 1024;

impl FileReadBuffer {
    fn unread(&self) -> &[u8] {
        &self.bytes[self.start..self.end]
    }

    /// Drops `count` unread bytes, which may end inside a line.
    fn consume(&mut self, count: usize) {
        self.valid_until = 0;
        self.consume_line(count);
    }

    /// Drops the `count` unread bytes of one whole line.
    fn consume_line(&mut self, count: usize) {
        self.start += count;
        self.searched = 0;
        if self.start == self.end {
            self.reset();
        }
    }

    fn reset(&mut self) {
        self.start = 0;
        self.end = 0;
        self.searched = 0;
        self.valid_until = 0;
        if self.bytes.len() > FILE_READ_BUFFER_KEEP_BYTES {
            self.bytes = Vec::new();
        }
    }

    /// Takes every unread byte.
    fn take_all(&mut self) -> Vec<u8> {
        let unread = self.unread().to_vec();
        self.reset();
        unread
    }

    /// The next line, when the buffer holds its line feed. The line loses
    /// its LF or CRLF.
    fn take_line(&mut self) -> Option<io::Result<String>> {
        let unread = &self.bytes[self.start..self.end];
        let Some(offset) = memchr::memchr(b'\n', &unread[self.searched..]) else {
            self.searched = unread.len();
            return None;
        };
        let end = self.searched + offset;
        let line = decode_file_line(&unread[..end]);
        self.consume_line(end + 1);
        Some(line)
    }

    /// Checks the whole lines the buffer holds from `start` on in one
    /// pass, and records how far they are UTF-8.
    fn validate_whole_lines(&mut self) {
        let unread = &self.bytes[self.start..self.end];
        let Some(last) = memchr::memrchr(b'\n', unread) else {
            return;
        };
        let valid = match std::str::from_utf8(&unread[..=last]) {
            Ok(_) => last + 1,
            // The lines before the one that holds the bad byte.
            Err(error) => {
                memchr::memrchr(b'\n', &unread[..error.valid_up_to()]).map_or(0, |feed| feed + 1)
            }
        };
        self.valid_until = self.start + valid;
    }

    /// Moves whole lines from the buffer into `lines` until it holds
    /// `max_lines` or the buffer has no further line feed. A line that is
    /// not UTF-8 ends the batch: it stays in the buffer when `lines`
    /// already holds earlier lines, and is consumed and returned as the
    /// error otherwise.
    fn take_lines(&mut self, lines: &mut Vec<Value>, max_lines: usize) -> io::Result<bool> {
        while lines.len() < max_lines {
            let unread = &self.bytes[self.start..self.end];
            let Some(offset) = memchr::memchr(b'\n', &unread[self.searched..]) else {
                self.searched = unread.len();
                return Ok(false);
            };
            let end = self.searched + offset;
            if self.start + end >= self.valid_until {
                self.validate_whole_lines();
            }
            let unread = &self.bytes[self.start..self.end];
            let line = &unread[..end];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if self.start + end < self.valid_until {
                // SAFETY: `validate_whole_lines` found the bytes up to
                // `valid_until` to be UTF-8 that starts at a line start,
                // and a line feed or a carriage return is never part of a
                // longer UTF-8 sequence, so each line among them is UTF-8.
                lines.push(Value::string(unsafe {
                    std::str::from_utf8_unchecked(line)
                }));
            } else if lines.is_empty() {
                let error = io_decode_utf8(line).map(drop);
                self.consume_line(end + 1);
                return error.map(|()| true);
            } else {
                return Ok(true);
            }
            self.consume_line(end + 1);
        }
        Ok(true)
    }

    /// The unread bytes as the file's last line, or `None` when there are
    /// none. The host reported the end of the file.
    fn take_last_line(&mut self) -> io::Result<Option<String>> {
        if self.unread().is_empty() {
            return Ok(None);
        }
        let line = decode_file_line(self.unread());
        self.reset();
        line.map(Some)
    }

    /// Reads once from `file` into the buffer and returns how many bytes
    /// came. Zero means the end of the file.
    fn fill(&mut self, file: &mut StdFile) -> io::Result<usize> {
        let fill = self.fill_bytes.max(FILE_READ_BUFFER_BYTES);
        self.fill_bytes = (fill * 2).min(FILE_READ_BUFFER_MAX_BYTES);
        let room = self.room_for(fill);
        let read = loop {
            match file.read(&mut self.bytes[self.end..room]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => break result,
            }
        };
        self.end += *read.as_ref().unwrap_or(&0);
        read
    }

    /// Moves the unread bytes to the front and makes room for `fill` more
    /// after them. Returns where that room ends.
    fn room_for(&mut self, fill: usize) -> usize {
        if self.start > 0 {
            self.bytes.copy_within(self.start..self.end, 0);
            self.end -= self.start;
            self.valid_until = self.valid_until.saturating_sub(self.start);
            self.start = 0;
        }
        let room = self.end + fill;
        if self.bytes.len() < room {
            self.bytes.resize(room, 0);
        }
        room
    }

    /// Reads into the buffer the bytes the host has in memory, on the
    /// calling thread, and returns how many came. Zero means the end of the
    /// file. `None` means the host would have to wait for them, or cannot
    /// say, so the read belongs on the blocking pool.
    ///
    /// A file that is read from start to end is in the host's page cache
    /// after its first read, so most fills take this path. The bytes then
    /// stay in the cache of the processor that uses them, and the task
    /// never parks.
    fn fill_cached(&mut self, file: &StdFile) -> Option<io::Result<usize>> {
        if self.fill_source == FillSource::Pool {
            return None;
        }
        let room = self.room_for(FILE_READ_BUFFER_BYTES);
        let buffer = &mut self.bytes[self.end..room];
        let read = match self.fill_source {
            FillSource::Memory => read_retrying(file, buffer),
            _ => match read_cached(file, buffer) {
                CachedRead::Read(read) => Ok(read),
                CachedRead::Waits => return None,
                // A file system that keeps its files in memory has nothing
                // to wait for, so a plain read does the same.
                CachedRead::Unsupported if file_is_in_memory(file) => {
                    self.fill_source = FillSource::Memory;
                    read_retrying(file, buffer)
                }
                CachedRead::Unsupported | CachedRead::Refused => {
                    self.fill_source = FillSource::Pool;
                    return None;
                }
            },
        };
        self.end += *read.as_ref().unwrap_or(&0);
        Some(read)
    }
}

/// Where a fill on the calling thread gets a file's bytes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum FillSource {
    /// The host's page cache, by a read that does not wait.
    #[default]
    Cache,
    /// A file system that keeps its files in memory, by a plain read.
    Memory,
    /// Nowhere: every fill goes to the blocking pool.
    Pool,
}

/// What a read that must not wait found.
#[cfg_attr(
    not(all(target_os = "linux", target_env = "gnu")),
    expect(dead_code, reason = "only Linux has a read that does not wait")
)]
enum CachedRead {
    /// This many bytes came. Zero is the end of the file.
    Read(usize),
    /// The host has to wait for the bytes.
    Waits,
    /// The file's file system has no read that does not wait.
    Unsupported,
    /// The read failed. The blocking read reports why.
    Refused,
}

/// A plain read of `file` into `buffer`, again after an interruption.
fn read_retrying(mut file: &StdFile, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match file.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

/// Reads from `file`'s position into `buffer` only what the host holds in
/// memory.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn read_cached(file: &StdFile, buffer: &mut [u8]) -> CachedRead {
    use std::os::fd::AsRawFd;
    let vector = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    loop {
        // SAFETY: the vector names `buffer`, which is writable for its
        // whole length, and an offset of -1 reads at the file's position.
        let read = unsafe { libc::preadv2(file.as_raw_fd(), &vector, 1, -1, libc::RWF_NOWAIT) };
        if let Ok(read) = usize::try_from(read) {
            return CachedRead::Read(read);
        }
        match io::Error::last_os_error().raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::EAGAIN) => return CachedRead::Waits,
            Some(libc::EOPNOTSUPP) => return CachedRead::Unsupported,
            _ => return CachedRead::Refused,
        }
    }
}

/// Whether `file` lies on a file system that keeps its files in memory.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn file_is_in_memory(file: &StdFile) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: `statfs` is plain data, and the call fills it for an open
    // descriptor.
    let kind = unsafe {
        let mut stat: libc::statfs = std::mem::zeroed();
        if libc::fstatfs(file.as_raw_fd(), &mut stat) != 0 {
            return false;
        }
        stat.f_type
    };
    // `ramfs` has no constant in `libc`.
    const RAMFS_MAGIC: libc::c_long = 0x8584_58f6;
    kind == libc::TMPFS_MAGIC || kind == RAMFS_MAGIC
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn read_cached(_file: &StdFile, _buffer: &mut [u8]) -> CachedRead {
    CachedRead::Refused
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn file_is_in_memory(_file: &StdFile) -> bool {
    false
}

/// A `list[str]` of `lines`, each a `str` value.
fn str_list_value(lines: Vec<Value>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("str"),
        elements: lines.into_iter().collect(),
        str_view: Default::default(),
    })
}

/// One line of a file as text, without the carriage return of a CRLF.
fn decode_file_line(line: &[u8]) -> io::Result<String> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    match std::str::from_utf8(line) {
        Ok(text) => Ok(text.to_owned()),
        Err(_) => io_decode_utf8(line),
    }
}

impl OpenFile {
    /// Everything left in the file: the bytes read ahead, then the rest
    /// from the host. Capped at `MAX_FILESYSTEM_READ_BYTES`.
    fn read_rest(&mut self, label: &str) -> io::Result<Vec<u8>> {
        let limit = MAX_FILESYSTEM_READ_BYTES.saturating_sub(self.read.unread().len());
        let rest = read_std_file_with_limit(&mut self.file, label, limit)?;
        if self.read.unread().is_empty() {
            return Ok(rest);
        }
        let mut bytes = self.read.take_all();
        bytes.extend_from_slice(&rest);
        Ok(bytes)
    }

    /// Fills the read buffer with bytes the host has in memory (see
    /// [`FileReadBuffer::fill_cached`]). A handle with unflushed writes
    /// flushes first, which may wait, so it reads on the blocking pool.
    fn fill_cached(&mut self, limit: usize) -> Option<io::Result<usize>> {
        if !self.pending.is_empty() || self.read.unread().len() >= limit {
            return None;
        }
        self.read.fill_cached(&self.file)
    }

    /// The next line of the file, read on the calling thread.
    fn read_line(&mut self) -> io::Result<Option<String>> {
        loop {
            if let Some(line) = self.read.take_line() {
                return line.map(Some);
            }
            if self.read.unread().len() >= MAX_STREAM_READ_BYTES {
                return Err(read_all_limit_error(
                    "file read_line",
                    MAX_STREAM_READ_BYTES,
                ));
            }
            if self.read.fill(&mut self.file)? == 0 {
                return self.read.take_last_line();
            }
        }
    }

    /// Reads from the host until the read buffer holds a line feed, and
    /// returns whether the file ended first.
    fn fill_for_lines(&mut self, label: &str) -> io::Result<bool> {
        loop {
            let unread = self.read.unread();
            let unread_len = unread.len();
            if memchr::memchr(b'\n', &unread[self.read.searched..]).is_some() {
                return Ok(false);
            }
            self.read.searched = unread_len;
            if unread_len >= MAX_STREAM_READ_BYTES {
                return Err(read_all_limit_error(label, MAX_STREAM_READ_BYTES));
            }
            if self.read.fill(&mut self.file)? == 0 {
                return Ok(true);
            }
        }
    }

    /// Adds the file's last line, which has no line feed, to `lines`. An
    /// invalid last line stays for the next call when lines before it are
    /// going out.
    fn take_last_lines(&mut self, lines: &mut Vec<Value>) -> io::Result<()> {
        if lines.is_empty() || std::str::from_utf8(self.read.unread()).is_ok() {
            lines.extend(self.read.take_last_line()?.map(Value::string));
        }
        Ok(())
    }

    /// Fills `lines` up to `max_lines` lines, read on the calling thread.
    /// Fewer mean the end of the file, or a line that is not UTF-8 next.
    fn read_lines(&mut self, lines: &mut Vec<Value>, max_lines: usize) -> io::Result<()> {
        loop {
            if self.read.take_lines(lines, max_lines)? {
                return Ok(());
            }
            if self.fill_for_lines("file read_lines")? {
                return self.take_last_lines(lines);
            }
        }
    }

    /// The next `max_bytes` bytes of the file, or the fewer that remain,
    /// read on the calling thread. `None` at the end of the file.
    fn read_chunk(&mut self, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
        let buffered = self.read.unread().len().min(max_bytes);
        // Storage for up to a buffer's worth is taken at once, so a chunk
        // read from the file does not grow through every smaller size.
        let mut chunk = Vec::with_capacity(max_bytes.min(FILE_READ_BUFFER_BYTES));
        chunk.extend_from_slice(&self.read.unread()[..buffered]);
        self.read.consume(buffered);
        if chunk.len() < max_bytes {
            let missing = (max_bytes - chunk.len()) as u64;
            (&mut self.file).take(missing).read_to_end(&mut chunk)?;
        }
        // A short last chunk does not keep the storage it did not fill.
        if chunk.len() < chunk.capacity() / 2 {
            chunk.shrink_to_fit();
        }
        Ok((!chunk.is_empty()).then_some(chunk))
    }

    /// See [`FileValue::seek`].
    fn seek(&mut self, target: io::SeekFrom) -> io::Result<u64> {
        self.flush_pending()?;
        let target = match target {
            io::SeekFrom::Current(delta) => {
                let unread = i64::try_from(self.read.unread().len()).unwrap_or(i64::MAX);
                io::SeekFrom::Current(delta.checked_sub(unread).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "file seek offset is out of range",
                    )
                })?)
            }
            other => other,
        };
        let position = self.file.seek(target).map_err(normalize_negative_seek)?;
        self.read.reset();
        Ok(position)
    }

    /// See [`FileValue::tell`].
    fn tell(&mut self) -> io::Result<u64> {
        self.flush_pending()?;
        let host = self.file.stream_position()?;
        Ok(host.saturating_sub(self.read.unread().len() as u64))
    }

    /// See [`FileValue::truncate`]. Only a handle opened for writing can
    /// be resized, and such a handle never reads ahead, so no buffered
    /// bytes can outlive the new end.
    fn truncate(&mut self, size: u64) -> io::Result<()> {
        self.flush_pending()?;
        self.file.set_len(size)
    }

    /// Hands the buffered bytes to the operating system. The buffer is
    /// emptied even when the write fails, so the failure is reported once
    /// and a later flush does not write a partly written prefix again.
    fn flush_pending(&mut self) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let result = self.file.write_all(&self.pending);
        self.pending.clear();
        result
    }
}

impl Drop for FileState {
    fn drop(&mut self) {
        let file = match self.file.get_mut() {
            Ok(file) => file,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(open) = file.as_mut() {
            let _ = open.flush_pending();
        }
    }
}

/// Every handle that buffers writes. Every filesystem operation and process
/// start flushes them all first, so the program and the processes it starts
/// see its writes no matter when a backend drops a handle it no longer uses.
/// A process that exits through `exit`, as a native program does after a
/// trap, runs no destructors, so the `atexit` hook flushes them too.
static BUFFERED_FILES: Mutex<Vec<Weak<FileState>>> = Mutex::new(Vec::new());
static BUFFERED_FILES_EXIT_HOOK: Once = Once::new();

fn register_buffered_file(state: &Arc<FileState>) {
    BUFFERED_FILES_EXIT_HOOK.call_once(|| {
        // SAFETY: the hook is a plain `extern "C"` function that catches its
        // own panics.
        unsafe {
            libc::atexit(flush_buffered_files_at_exit);
        }
    });
    let mut files = lock_mutex(&BUFFERED_FILES);
    files.retain(|file| file.strong_count() > 0);
    // Writes through two handles to one file must reach it in the order the
    // program made them, so once a second handle opens a file that another
    // still writes, neither buffers: each write goes to the host at once.
    let siblings = files
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|other| may_share_file(other.identity, state.identity))
        .collect::<Vec<_>>();
    if !siblings.is_empty() {
        for handle in siblings.iter().chain([state]) {
            if let Some(open) = lock_mutex(&handle.file).as_mut() {
                let _ = open.flush_pending();
                open.buffered = false;
            }
        }
    }
    files.push(Arc::downgrade(state));
}

/// Hands every open handle's buffered writes to the operating system, in
/// the order the handles were opened, ignoring failures.
pub fn flush_buffered_files() {
    flush_other_buffered_files(None);
}

/// [`flush_buffered_files`], except for `skip`, a handle that is about to
/// flush itself and report a failure. The writes run on the blocking pool,
/// so a slow disk never holds up the worker thread's other tasks; with
/// nothing buffered there is no trip to the pool.
fn flush_other_buffered_files(skip: Option<&Arc<FileState>>) {
    let files = buffered_files_with_pending(skip);
    if files.is_empty() {
        return;
    }
    let flush = move || {
        write_pending_buffers(files);
        Ok(())
    };
    // No cancellation: the bytes were written by the program and must reach
    // the host before the call that asked for the flush goes on.
    let _ = run_blocking_io(flush, None);
}

fn buffered_files_with_pending(skip: Option<&Arc<FileState>>) -> Vec<Arc<FileState>> {
    let mut files = lock_mutex(&BUFFERED_FILES);
    files.retain(|file| file.strong_count() > 0);
    files
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|state| skip.is_none_or(|skip| !Arc::ptr_eq(state, skip)))
        .filter(|state| {
            try_lock_mutex(&state.file)
                .is_none_or(|file| file.as_ref().is_some_and(|open| !open.pending.is_empty()))
        })
        .collect()
}

fn write_pending_buffers(files: Vec<Arc<FileState>>) {
    for state in files {
        if let Some(open) = lock_mutex(&state.file).as_mut() {
            let _ = open.flush_pending();
        }
    }
}

extern "C" fn flush_buffered_files_at_exit() {
    // The process is exiting, and the blocking pool may be gone already.
    let _ = panic::catch_unwind(|| write_pending_buffers(buffered_files_with_pending(None)));
}

struct TcpListenerState {
    listener: Mutex<Option<StdTcpListener>>,
}

struct TcpStreamState {
    stream: Mutex<Option<StdTcpStream>>,
    /// Bytes `read_line` received past its line. Locked only while
    /// `stream` is held.
    read_ahead: Mutex<ReadAheadBuffer>,
}

struct UdpSocketState {
    socket: Mutex<Option<StdUdpSocket>>,
}

#[path = "http_listener.rs"]
mod http_listener;

struct HttpListenerState {
    http2: Box<dyn http_listener::Incoming>,
    listener: Mutex<Option<StdTcpListener>>,
}

struct HttpExchangeState {
    response: Mutex<Option<http_listener::Response>>,
    _budget: Option<Box<dyn Send + Sync>>,
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct WebSocketListenerState {
    listener: Mutex<Option<StdTcpListener>>,
}

enum WebSocketStateKind {
    Plain(Box<WebSocket<StdTcpStream>>),
    MaybeTls(Box<WebSocket<MaybeTlsStream<StdTcpStream>>>),
}

struct WebSocketState {
    socket: Mutex<Option<WebSocketStateKind>>,
    busy: AtomicBool,
    closed: AtomicBool,
}

struct ProcessChildState {
    child: Mutex<Option<StdChild>>,
    waited: Mutex<Option<StdExitStatus>>,
    process_group: Option<ProcessGroup>,
    stdin: Option<ProcessPipeValue>,
    stdout: Option<ProcessPipeValue>,
    stderr: Option<ProcessPipeValue>,
}

/// A child's input pipe as the runtime holds it. Windows cannot wait on a
/// pipe, so there it is one end of a socket bridged to the pipe.
#[cfg(unix)]
type ChildInputPipe = StdChildStdin;
#[cfg(unix)]
type ChildOutputPipe = StdChildStdout;
#[cfg(unix)]
type ChildErrorPipe = StdChildStderr;
#[cfg(windows)]
type ChildInputPipe = crate::pipe_bridge::BridgedPipe;
#[cfg(windows)]
type ChildOutputPipe = crate::pipe_bridge::BridgedPipe;
#[cfg(windows)]
type ChildErrorPipe = crate::pipe_bridge::BridgedPipe;

enum ProcessPipeKind {
    Stdin(ChildInputPipe),
    Stdout(ChildOutputPipe),
    Stderr(ChildErrorPipe),
}

struct ProcessPipeState {
    pipe: Mutex<Option<ProcessPipeKind>>,
}

struct ProcessCompletedState {
    status: Value,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

struct ProcessSupervisorState {
    services: Mutex<BTreeMap<String, ProcessSupervisorEntry>>,
}

#[derive(Clone)]
struct ProcessSupervisorSpec {
    command: Vec<String>,
    cwd: Option<String>,
    env: Vec<(String, String)>,
    stdin: ProcessStdioConfig,
    stdout: ProcessStdioConfig,
    stderr: ProcessStdioConfig,
    restart: ProcessRestartPolicy,
    backoff: StdDuration,
    max_restarts: Option<i32>,
    group: bool,
}

struct ProcessSupervisorEntry {
    spec: Arc<ProcessSupervisorSpec>,
    child: Option<ProcessChildValue>,
    restart_count: i32,
    pending_restart_status: Option<StdExitStatus>,
    next_restart_at: Option<Instant>,
}

pub enum ProcessChildWaitStatus {
    Exited(StdExitStatus),
    TimedOut,
    Cancelled,
    Failed(io::Error),
}

pub enum ProcessSupervisorWaitStatus {
    Event(Value),
    TimedOut,
    Cancelled,
}

enum SupervisorRestartSchedule {
    Deadline(Instant),
    Failed(Value),
}

#[derive(Clone, Copy)]
pub enum ProcessStdioConfig {
    Inherit,
    Null,
    Pipe,
}

impl ProcessStdioConfig {
    fn as_stdio(self) -> StdProcessStdio {
        match self {
            Self::Inherit => StdProcessStdio::inherit(),
            Self::Null => StdProcessStdio::null(),
            Self::Pipe => StdProcessStdio::piped(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessRestartPolicy {
    Never,
    OnFailure,
    Always,
}

struct UnixListenerState {
    listener: Mutex<Option<StdUnixListener>>,
}

struct UnixStreamState {
    stream: Mutex<Option<StdUnixStream>>,
    /// Bytes `read_line` received past its line. Locked only while
    /// `stream` is held.
    read_ahead: Mutex<ReadAheadBuffer>,
}

struct TlsListenerState {
    listener: Mutex<Option<StdTcpListener>>,
    config: Arc<ServerConfig>,
}

struct PendingTlsServerHandshake {
    stream: rustls::StreamOwned<ServerConnection, StdTcpStream>,
    deadline: Option<Instant>,
}

enum TlsStreamKind {
    Client(rustls::StreamOwned<ClientConnection, StdTcpStream>),
    Server(rustls::StreamOwned<ServerConnection, StdTcpStream>),
}

type TlsClientStream = rustls::StreamOwned<ClientConnection, StdTcpStream>;

struct TlsStreamState {
    stream: Mutex<Option<TlsStreamKind>>,
    busy: AtomicBool,
    closed: AtomicBool,
}

struct ProtocolOperationGuard<'a> {
    busy: &'a AtomicBool,
}

impl Drop for ProtocolOperationGuard<'_> {
    fn drop(&mut self) {
        self.busy.store(false, Ordering::Release);
    }
}

#[derive(Clone, Debug)]
pub enum TaskExecutionResult {
    Ready(std::result::Result<Value, Diagnostic>),
    Cancelled,
}

pub struct LightweightTaskFailureSignal(pub Diagnostic);

enum TaskHandle {
    Running,
    Completed(TaskExecutionResult),
}

/// The flags whose setting cancels a task. They are shared, so a copy of
/// the context, which every blocking operation takes, is one count.
#[derive(Clone, Default)]
pub struct CancellationContext {
    flags: Arc<[Arc<RuntimeWakeSignal>]>,
}

struct ReactorRecvSubscription {
    target: ReactorSubscription,
    ignore_closed: bool,
}

#[derive(Default)]
struct RuntimeWakeSignal {
    value: AtomicBool,
    reactor_subscribers: Mutex<IdHashMap<ReactorSubscriptionKey, ReactorSubscription>>,
}

impl RuntimeWakeSignal {
    fn new(value: bool) -> Self {
        Self {
            value: AtomicBool::new(value),
            reactor_subscribers: Mutex::new(IdHashMap::default()),
        }
    }

    fn load(&self, ordering: Ordering) -> bool {
        self.value.load(ordering)
    }

    fn store(&self, value: bool, ordering: Ordering) {
        let previous = self.value.swap(value, ordering);
        if value && !previous {
            wake_reactor_subscribers(&self.reactor_subscribers);
        }
    }

    fn subscribe(&self, subscription: &ReactorSubscription) {
        subscribe_reactor_target(&self.reactor_subscribers, subscription);
    }

    fn unsubscribe(&self, subscription: &ReactorSubscription) {
        unsubscribe_reactor_target(&self.reactor_subscribers, subscription);
    }
}

fn subscribe_reactor_target(
    subscribers: &Mutex<IdHashMap<ReactorSubscriptionKey, ReactorSubscription>>,
    subscription: &ReactorSubscription,
) {
    lock_mutex(subscribers)
        .entry(subscription.identity())
        .or_insert_with(|| subscription.clone());
}

fn unsubscribe_reactor_target(
    subscribers: &Mutex<IdHashMap<ReactorSubscriptionKey, ReactorSubscription>>,
    subscription: &ReactorSubscription,
) {
    lock_mutex(subscribers).remove(&subscription.identity());
}

fn wake_reactor_subscribers(
    subscribers: &Mutex<IdHashMap<ReactorSubscriptionKey, ReactorSubscription>>,
) {
    let targets = std::mem::take(&mut *lock_mutex(subscribers));
    let mut targets: Vec<_> = targets.into_values().collect();
    targets.sort_unstable_by_key(ReactorSubscription::identity);
    for target in targets {
        let _ = target.wake();
    }
}

enum TaskYield {
    Wait(TaskWaitRegistration),
    YieldNow,
    Exit,
}

#[derive(Clone)]
struct TaskWaitRegistration {
    recv_channels: Vec<ChannelValue>,
    ignore_closed_recv_channels: bool,
    send_channels: Vec<ChannelValue>,
    task_waits: Vec<TaskValue>,
    deadline: Option<Instant>,
    cancellation: Option<CancellationContext>,
    fd_wait: Option<FdWaitRegistration>,
}

#[derive(Clone)]
struct TaskWaitReachability {
    recv_channels: Vec<Weak<ChannelState>>,
    ignore_closed_recv_channels: bool,
    send_channels: Vec<Weak<ChannelState>>,
    task_waits: Vec<Weak<TaskState>>,
    deadline: Option<Instant>,
    cancellation: Option<CancellationContext>,
}

#[derive(Clone, Copy)]
struct FdWaitRegistration {
    fd: RawIo,
    events: i16,
}

#[path = "task_preemption.rs"]
mod task_preemption;

struct LightweightTaskContext {
    foreign_borrow: Cell<Option<blocking_foreign::ForeignBorrow>>,
    spawn_target: LightweightTaskSpawnTarget,
    task_id: u64,
    /// Worker that owns the latest dispatch. The stack stays on its carrier.
    worker_index: Cell<usize>,
    yielder: Cell<*const Yielder<RuntimeSchedulerWakeReason, TaskYield>>,
    cancellation: Option<CancellationContext>,
    task_state: Weak<TaskState>,
    /// The queues this task already registered with, as a sender (`true`)
    /// or a receiver. A registration lasts while the task lives, so each
    /// queue operation after the first skips the registry's lock. The weak
    /// reference keeps the queue's address from being reused.
    registered_queue_roles: RefCell<Vec<(Weak<ChannelState>, bool)>>,
    /// The `sync` cells this task holds.
    sync_holder: sync_host::HolderState,
    /// The workers this task runs on, when it runs on a coordinator.
    workers: Option<Arc<LightweightWorkerCoordinator>>,
}

/// How many queue roles a task remembers. A task that uses more queues
/// registers again for the rest, which is what it did before.
const REGISTERED_QUEUE_ROLE_MEMO: usize = 8;

struct LightweightTaskRecord {
    /// Execution budget excluding time spent behind other ready tasks.
    remaining: StdDuration,
    preempted: bool,
    state: Arc<TaskState>,
    context: Rc<LightweightTaskContext>,
    coroutine: Coroutine<RuntimeSchedulerWakeReason, TaskYield, TaskExecutionResult>,
    forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
    /// Writable extent of the task's coroutine stack, published while the
    /// task runs so the interpreter can refuse a call that would hit the
    /// allocator's guard region.
    stack_bounds: TaskStackBounds,
    /// The capacity the stack was requested with, so the stack can return
    /// to the pool once the coroutine has ended.
    stack_size: usize,
    stack_home: Option<Arc<Mutex<TaskStackPool>>>,
}

/// The writable extent of one lightweight task's coroutine stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskStackBounds {
    /// Lowest address a frame may occupy. The platform allocator's guard
    /// layout below it is excluded, so `stack pointer - usable_limit` is
    /// writable headroom rather than mapped address space.
    pub usable_limit: usize,
    /// Highest address of the stack (the initial stack pointer).
    pub base: usize,
}

impl TaskStackBounds {
    /// Writable capacity in bytes, `base - usable_limit`; tests use it to
    /// attribute headroom probes to the task whose capacity they requested.
    #[cfg(any(test, feature = "test-support"))]
    pub fn usable_capacity(self) -> usize {
        self.base.saturating_sub(self.usable_limit)
    }
}

/// Size of a host memory page, cached after the first query.
#[cfg(unix)]
pub fn host_page_size() -> usize {
    static PAGE_SIZE: OnceLock<usize> = OnceLock::new();
    *PAGE_SIZE.get_or_init(|| {
        // SAFETY: `sysconf` reads a process-wide constant and has no
        // preconditions.
        let queried = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(queried)
            .ok()
            .filter(|size| *size > 0 && size.is_power_of_two())
            // A failed query cannot happen on a maintained host; if it did,
            // over-reserving with the largest common page size keeps the
            // probe conservative.
            .unwrap_or(64 * 1024)
    })
}

/// Bytes at the low end of a `DefaultStack` mapping that a frame must never
/// touch. `Stack::limit` is documented to include the guard pages, so it
/// names the start of the mapping rather than the first writable byte;
/// treating it as writable would overstate headroom by the guard layout and
/// let a call pass the interpreter's probe with only guard pages "remaining".
#[cfg(unix)]
fn task_stack_guard_bytes(_stack: &DefaultStack) -> usize {
    // corosensei maps exactly one `PROT_NONE` page below the page-rounded
    // writable capacity on every Unix target.
    host_page_size()
}

#[cfg(windows)]
fn task_stack_guard_bytes(stack: &DefaultStack) -> usize {
    // corosensei's Windows layout, from the low end of the reservation: one
    // hard guard page, the thread stack guarantee, and a soft guard region of
    // one page (two on 64-bit targets) that the kernel shifts downward as the
    // stack commits. The overflow exception fires once the soft guard and the
    // guarantee can no longer move, so writable space ends above all three.
    // Windows uses 4 KiB pages on every architecture the platform allocator
    // supports; the extra page keeps the estimate conservative if that
    // assumption is ever wrong by one page.
    const WINDOWS_PAGE_SIZE: usize = 4096;
    let soft_guard = if cfg!(target_pointer_width = "64") {
        2 * WINDOWS_PAGE_SIZE
    } else {
        WINDOWS_PAGE_SIZE
    };
    let guarantee = stack.teb_fields().GuaranteedStackBytes;
    WINDOWS_PAGE_SIZE
        .saturating_add(soft_guard)
        .saturating_add(guarantee)
        .saturating_add(WINDOWS_PAGE_SIZE)
}

/// The writable extent of a freshly allocated coroutine stack.
pub fn task_stack_bounds(stack: &DefaultStack) -> TaskStackBounds {
    let base = stack.base().get();
    let mapping_start = stack.limit().get();
    let usable_limit = mapping_start
        .saturating_add(task_stack_guard_bytes(stack))
        .min(base);
    TaskStackBounds { usable_limit, base }
}

thread_local! {
    static CURRENT_TASK_STACK_BOUNDS: Cell<Option<TaskStackBounds>> = const { Cell::new(None) };
}

struct TaskStackBoundsGuard(Option<TaskStackBounds>);

impl Drop for TaskStackBoundsGuard {
    fn drop(&mut self) {
        CURRENT_TASK_STACK_BOUNDS.with(|bounds| bounds.set(self.0));
    }
}

fn enter_task_stack_bounds(bounds: TaskStackBounds) -> TaskStackBoundsGuard {
    TaskStackBoundsGuard(CURRENT_TASK_STACK_BOUNDS.with(|current| current.replace(Some(bounds))))
}

/// Keeps a thread's own stack declared as the stack its code runs on, until
/// dropped.
pub struct ThreadStackBounds(#[allow(dead_code)] TaskStackBoundsGuard);

/// Bytes at the low end of a thread stack that [`enter_thread_stack_bounds`]
/// leaves out: the guard pages, and what the thread used before the call.
const THREAD_STACK_MARGIN: usize = 64 * 1024;

/// Declares the stack of the calling thread, which was created with
/// `stack_size` bytes, as the stack its code runs on, so code that runs
/// outside any task can still tell how much stack is left. Call it near the
/// top of the thread.
pub fn enter_thread_stack_bounds(stack_size: usize) -> ThreadStackBounds {
    let marker = 0u8;
    let base = std::ptr::addr_of!(marker) as usize;
    let usable_limit = base
        .saturating_sub(stack_size)
        .saturating_add(THREAD_STACK_MARGIN)
        .min(base);
    ThreadStackBounds(enter_task_stack_bounds(TaskStackBounds {
        usable_limit,
        base,
    }))
}

/// Declares a stack whose writable part ends at `floor`, until the guard
/// drops, so a test can make the running stack look exhausted.
#[cfg(test)]
pub(crate) fn enter_stack_floor_for_test(floor: usize) -> ThreadStackBounds {
    ThreadStackBounds(enter_task_stack_bounds(TaskStackBounds {
        usable_limit: floor,
        base: usize::MAX,
    }))
}

/// The lowest writable address of the coroutine stack this thread runs on,
/// or `None` outside a task.
pub(crate) fn current_task_stack_floor() -> Option<usize> {
    CURRENT_TASK_STACK_BOUNDS
        .with(|bounds| bounds.get())
        .map(|bounds| bounds.usable_limit)
}

/// Writable bytes of the running lightweight task's coroutine stack that
/// remain below the caller's frame, or `None` outside a task.
pub fn task_stack_headroom() -> Option<usize> {
    let bounds = CURRENT_TASK_STACK_BOUNDS.with(|bounds| bounds.get())?;
    let marker = 0u8;
    let stack_pointer = std::ptr::addr_of!(marker) as usize;
    let headroom = stack_pointer.saturating_sub(bounds.usable_limit);
    #[cfg(any(test, feature = "test-support"))]
    task_stack_observation::record(bounds, headroom);
    Some(headroom)
}

/// Test-only capture of every headroom probe, so a test can measure how much
/// stack the interpreter consumes between consecutive Aura calls on a task
/// whose stack it can identify by writable capacity.
#[cfg(any(test, feature = "test-support"))]
pub mod task_stack_observation {
    use super::{lock_mutex, TaskStackBounds};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    #[derive(Clone, Copy, Debug)]
    pub struct TaskStackHeadroomObservation {
        pub usable_capacity: usize,
        pub headroom: usize,
    }

    static RECORDING: AtomicBool = AtomicBool::new(false);
    static OBSERVATIONS: Mutex<Vec<TaskStackHeadroomObservation>> = Mutex::new(Vec::new());

    pub(super) fn record(bounds: TaskStackBounds, headroom: usize) {
        if !RECORDING.load(Ordering::Relaxed) {
            return;
        }
        lock_mutex(&OBSERVATIONS).push(TaskStackHeadroomObservation {
            usable_capacity: bounds.usable_capacity(),
            headroom,
        });
    }

    pub fn start_recording() {
        lock_mutex(&OBSERVATIONS).clear();
        RECORDING.store(true, Ordering::SeqCst);
    }

    /// Stops recording and returns the probes seen on tasks whose writable
    /// capacity is exactly `usable_capacity`, in probe order.
    pub fn stop_recording(usable_capacity: usize) -> Vec<usize> {
        RECORDING.store(false, Ordering::SeqCst);
        lock_mutex(&OBSERVATIONS)
            .drain(..)
            .filter(|observation| observation.usable_capacity == usable_capacity)
            .map(|observation| observation.headroom)
            .collect()
    }
}

type LightweightTaskEntry =
    Box<dyn FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static>;

struct PreparedLightweightTask {
    /// When the task was started, so a busy worker can tell how long it
    /// has waited for a worker.
    spawned_at: Instant,
    state: Arc<TaskState>,
    stack: PooledTaskStack,
    cancellation: Option<CancellationContext>,
    entry: LightweightTaskEntry,
    forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
}

#[derive(Clone)]
enum LightweightTaskSpawnTarget {
    Local(Rc<RefCell<VecDeque<PreparedLightweightTask>>>),
    /// A task on worker `worker_index`. Its newest child waits in the
    /// worker's newest slot, which other workers leave alone until it has
    /// waited `NEWEST_CHILD_STEAL_AGE`, so a spawn the parent joins at once
    /// stays on one core. An older child moves to the worker's stealable
    /// inbox, where an idle worker may take it before it first runs.
    Worker {
        workers: Arc<LightweightWorkerCoordinator>,
        worker_index: usize,
    },
}

struct LightweightTaskWait {
    key: WaitKey,
    registration: TaskWaitRegistration,
    subscription: ReactorSubscription,
}

struct LightweightTaskScheduler {
    next_task_id: u64,
    next_wait_epoch: u64,
    spawn_requests: Rc<RefCell<VecDeque<PreparedLightweightTask>>>,
    ready: VecDeque<(u64, RuntimeSchedulerWakeReason)>,
    advanced_grant: bool,
    waiting: IdHashMap<u64, LightweightTaskWait>,
    tasks: IdHashMap<u64, LightweightTaskRecord>,
    reactor: RuntimeReactor,
    reactor_failure: Option<Diagnostic>,
    ready_turns_since_local_reactor_poll: u32,
    ready_turns_since_io_reactor_poll: u32,
    /// Ready turns since this worker last admitted a task from its own
    /// stealable inbox, so a busy ready queue cannot starve the inbox.
    ready_turns_since_inbox_admission: u32,
    /// When this worker last admitted a starved child while busy.
    last_starvation_admission: Option<Instant>,
    worker_index: usize,
    workers: Option<Arc<LightweightWorkerCoordinator>>,
}

struct LightweightWorkerInbox {
    dispatches: task_preemption::DispatchQueue,
    /// Tasks that have never run, waiting for this worker or for an idle
    /// worker that steals them.
    requests: Mutex<VecDeque<PreparedLightweightTask>>,
    /// `requests.len()`, readable without the lock.
    queued: AtomicUsize,
    /// The newest child of a task on this worker, with the time it arrived.
    newest: Mutex<Option<(PreparedLightweightTask, Instant)>>,
    /// Whether `newest` holds a child, readable without the lock.
    has_newest: AtomicBool,
    /// Set once this worker's scheduler is running. Nobody steals from a
    /// worker before then, so a worker that fails to start cancels the
    /// tasks placed on it instead of another worker running them.
    started: AtomicBool,
    /// Set while this worker is about to block, or is blocked, in its
    /// poller with nothing to run. Whoever clears it wakes the worker.
    parked: AtomicBool,
    reactor: Mutex<Option<ReactorHandle>>,
    cleanup_complete: AtomicBool,
}

struct LightweightWorkerCoordinator {
    inboxes: Vec<LightweightWorkerInbox>,
    next_worker: AtomicUsize,
    next_task_id: AtomicU64,
    pending_requests: AtomicUsize,
    /// How many inboxes have `parked` set.
    parked_workers: AtomicUsize,
    /// How many idle workers are looking for work to steal.
    searching: AtomicUsize,
    shutdown: AtomicBool,
    cleanup_workers: AtomicUsize,
    fatal: Mutex<Option<Diagnostic>>,
    /// Tasks ever placed on these workers: the root and every child,
    /// counted before each is queued. While it is one, the root is the
    /// only task there is, so nothing else can run, wait or cancel.
    started_tasks: AtomicUsize,
    /// Whether the workers outlive their root task, as the workers of a
    /// library do (ADR-0205): they stop only when told to.
    serves_library: bool,
}

// Deep HTTP, TLS, and WebSocket library frames run on the bounded protocol
// service, keeping ordinary guarded lightweight-task stacks compact.
// The MIR interpreter can nest several large checked-dispatch frames before a
// task reaches a blocking host call. Keep enough headroom for ordinary builtin
// function values; the run-pass fixture suite pins this path.
const LIGHTWEIGHT_TASK_STACK_SIZE: usize = 768 * 1024;
/// Stack reserved for the root task that executes the program entry; it is
/// mapped lazily, so the reservation costs only address space.
pub const ROOT_LIGHTWEIGHT_TASK_STACK_SIZE: usize = 64 * 1024 * 1024;

static ROOT_TASK_STACK_SIZE: AtomicUsize = AtomicUsize::new(ROOT_LIGHTWEIGHT_TASK_STACK_SIZE);

/// Sets the stack every later root task of this process reserves. The MIR
/// interpreter asks for more than the default, because one Aura call takes
/// far more of its stack than a compiled call does.
pub fn set_root_task_stack_size(bytes: usize) {
    ROOT_TASK_STACK_SIZE.store(bytes, Ordering::Relaxed);
}

/// The stack a root task reserves.
pub fn root_task_stack_size() -> usize {
    ROOT_TASK_STACK_SIZE.load(Ordering::Relaxed)
}
#[cfg(test)]
thread_local! {
    static FAIL_NEXT_LIGHTWEIGHT_TASK_STACK_ALLOCATION: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
pub fn fail_next_lightweight_task_stack_allocation() {
    FAIL_NEXT_LIGHTWEIGHT_TASK_STACK_ALLOCATION.with(|fail| fail.set(true));
}

pub fn allocate_lightweight_task_stack(
    stack_size: usize,
) -> std::result::Result<DefaultStack, Diagnostic> {
    #[cfg(test)]
    if FAIL_NEXT_LIGHTWEIGHT_TASK_STACK_ALLOCATION.with(|fail| fail.replace(false)) {
        return Err(Diagnostic::coded(
            "AU4005",
            "injected Aura task stack allocation failure",
        ));
    }
    DefaultStack::new(stack_size).map_err(|error| {
        Diagnostic::coded(
            "AU4005",
            format!("failed to allocate Aura task stack: {error}"),
        )
    })
}

/// A task stack together with the capacity it was requested with. The pool
/// hands a stack only to a request of exactly that capacity, so reuse never
/// changes the accepted stack contract.
pub(crate) struct PooledTaskStack {
    pub(crate) stack: DefaultStack,
    pub(crate) size: usize,
    /// The pool of the thread that handed the stack out. A task stolen by
    /// another worker returns its stack there, so a worker that spawns many
    /// children keeps reusing stacks while other workers run them.
    home: Option<Arc<Mutex<TaskStackPool>>>,
}

/// Most stacks one worker keeps for reuse while it has work. A burst of
/// task exits, such as a cancelled group of parked children, returns every
/// stack here instead of unmapping each one: in a process with threads on
/// several cores each `munmap` waits for a TLB shootdown on all of them.
const TASK_STACK_POOL_MAX_STACKS: usize = 1024;
/// Most reserved address space, in bytes, one worker's pool keeps.
const TASK_STACK_POOL_MAX_BYTES: usize = 1024 * 1024 * 1024;
/// What an idle worker trims its pool back to, so the touched pages of a
/// burst's stacks do not stay resident after it.
const TASK_STACK_POOL_IDLE_STACKS: usize = 32;
const TASK_STACK_POOL_IDLE_BYTES: usize = 32 * 1024 * 1024;
/// Most stacks an idle worker unmaps before it next polls, which bounds how
/// long trimming can delay a wake, and how long it polls before the next
/// batch.
const TASK_STACK_POOL_TRIM_BATCH: usize = 16;
const TASK_STACK_POOL_TRIM_INTERVAL: StdDuration = StdDuration::from_millis(1);
/// How long a pool must go without handing out a stack before an idle
/// worker trims it. A worker that starts a group of tasks, waits for them,
/// and starts the next is idle for microseconds at a time, and would map
/// again for each group what it had just unmapped.
const TASK_STACK_POOL_QUIET: StdDuration = StdDuration::from_millis(10);

/// Stacks of finished tasks that this thread keeps for the next task of the
/// same capacity. A stack enters only after its coroutine has ended, so no
/// frame on it is live; its guard page stays mapped and inaccessible. The
/// contents are not cleared, since no Aura value can read a dead frame.
#[derive(Default)]
struct TaskStackPool {
    stacks: Vec<PooledTaskStack>,
    bytes: usize,
    /// Whether the pool handed out a stack since an idle worker last looked.
    taken: bool,
    /// When an idle worker first found that it had handed out none since.
    quiet_since: Option<Instant>,
}

impl TaskStackPool {
    fn take(&mut self, size: usize) -> Option<DefaultStack> {
        self.taken = true;
        if self.stacks.is_empty() {
            return None;
        }
        let index = self.stacks.iter().rposition(|entry| entry.size == size)?;
        let entry = self.stacks.swap_remove(index);
        self.bytes -= entry.size;
        Some(entry.stack)
    }

    /// Keeps `stack` unless the pool is full, in which case the caller's
    /// value drops and unmaps it.
    fn give(&mut self, mut entry: PooledTaskStack) -> Option<PooledTaskStack> {
        entry.home = None;
        if self.stacks.len() >= TASK_STACK_POOL_MAX_STACKS
            || self.bytes.saturating_add(entry.size) > TASK_STACK_POOL_MAX_BYTES
        {
            return Some(entry);
        }
        self.bytes += entry.size;
        self.stacks.push(entry);
        None
    }

    /// Takes out up to `TASK_STACK_POOL_TRIM_BATCH` of the oldest stacks
    /// above the idle bound.
    fn trim_for_idle(&mut self) -> Vec<PooledTaskStack> {
        let mut surplus = 0;
        let mut bytes = self.bytes;
        while surplus < TASK_STACK_POOL_TRIM_BATCH
            && surplus < self.stacks.len()
            && (self.stacks.len() - surplus > TASK_STACK_POOL_IDLE_STACKS
                || bytes > TASK_STACK_POOL_IDLE_BYTES)
        {
            bytes -= self.stacks[surplus].size;
            surplus += 1;
        }
        self.bytes = bytes;
        self.stacks.drain(..surplus).collect()
    }

    /// Whether the pool has handed out no stack for
    /// [`TASK_STACK_POOL_QUIET`], as far as the idle worker that asks saw.
    fn is_quiet(&mut self, now: Instant) -> bool {
        if std::mem::take(&mut self.taken) {
            self.quiet_since = None;
        }
        let since = *self.quiet_since.get_or_insert(now);
        now.duration_since(since) >= TASK_STACK_POOL_QUIET
    }

    fn above_idle_bound(&self) -> bool {
        self.stacks.len() > TASK_STACK_POOL_IDLE_STACKS || self.bytes > TASK_STACK_POOL_IDLE_BYTES
    }
}

/// Unmaps a batch of this thread's pooled stacks above the idle bound.
/// Returns whether stacks above it remain, so the caller can come back
/// before it blocks for long.
pub(crate) fn trim_idle_task_stack_pool() -> bool {
    TASK_STACK_POOL
        .try_with(|pool| {
            let (surplus, remaining) = {
                let mut pool = lock_mutex(pool);
                // A pool within the idle bound, as it is on nearly every
                // idle turn, has nothing to take out.
                if !pool.above_idle_bound() {
                    return false;
                }
                if !pool.is_quiet(Instant::now()) {
                    return true;
                }
                let surplus = pool.trim_for_idle();
                (surplus, pool.above_idle_bound())
            };
            // Unmap outside the lock, so other workers can return stacks.
            drop(surplus);
            remaining
        })
        .unwrap_or(false)
}

thread_local! {
    static TASK_STACK_POOL: Arc<Mutex<TaskStackPool>> = Arc::new(Mutex::new(TaskStackPool::default()));
}

#[cfg(any(test, feature = "test-support"))]
pub fn task_stack_pool_len() -> usize {
    TASK_STACK_POOL
        .try_with(|pool| lock_mutex(pool).stacks.len())
        .unwrap_or(0)
}

pub(crate) fn take_pooled_task_stack(
    size: usize,
) -> std::result::Result<PooledTaskStack, Diagnostic> {
    #[cfg(test)]
    let injected_failure = FAIL_NEXT_LIGHTWEIGHT_TASK_STACK_ALLOCATION.with(|fail| fail.get());
    #[cfg(not(test))]
    let injected_failure = false;
    let home = TASK_STACK_POOL.try_with(Arc::clone).ok();
    if !injected_failure {
        let reused = home.as_ref().and_then(|pool| lock_mutex(pool).take(size));
        if let Some(stack) = reused {
            return Ok(PooledTaskStack { stack, size, home });
        }
    }
    Ok(PooledTaskStack {
        stack: allocate_lightweight_task_stack(size)?,
        size,
        home,
    })
}

/// Where a pooled stack goes back to once the coroutine that runs on it is
/// done. Generators keep it beside their coroutine, which owns the stack.
pub(crate) struct TaskStackReturn {
    size: usize,
    home: Option<Arc<Mutex<TaskStackPool>>>,
}

impl PooledTaskStack {
    pub(crate) fn into_parts(self) -> (DefaultStack, TaskStackReturn) {
        let Self { stack, size, home } = self;
        (stack, TaskStackReturn { size, home })
    }
}

impl TaskStackReturn {
    /// Returns `stack`, whose coroutine must be done, to its pool.
    pub(crate) fn recycle(self, stack: DefaultStack) {
        recycle_task_stack(PooledTaskStack {
            stack,
            size: self.size,
            home: self.home,
        });
    }
}

/// Returns a finished task's stack to the pool it came from, or unmaps it
/// when that pool is full.
pub(crate) fn recycle_task_stack(mut entry: PooledTaskStack) {
    let Some(home) = entry.home.take() else {
        return;
    };
    let overflow = lock_mutex(&home).give(entry);
    drop(home);
    drop(overflow);
}

pub const MAX_FILESYSTEM_READ_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_STREAM_READ_BYTES: usize = 64 * 1024 * 1024;
const MAX_TLS_CONFIG_BYTES: usize = MAX_STREAM_READ_BYTES;
const MAX_UDP_DATAGRAM_BYTES: usize = 65_535;
const MAX_WEBSOCKET_MESSAGE_BYTES: usize = 64 << 20;
const MAX_WEBSOCKET_FRAME_BYTES: usize = 16 << 20;
const MAX_WEBSOCKET_WRITE_BUFFER_BYTES: usize = 16 << 20;
const DEFAULT_TLS_HANDSHAKE_TIMEOUT: StdDuration = StdDuration::from_secs(10);
/// The longest a WebSocket listener waits for one client's handshake.
const WEBSOCKET_HANDSHAKE_TIMEOUT: StdDuration = StdDuration::from_secs(10);
/// The longest an HTTP listener waits for one client to send its request,
/// and an exchange waits for its response to be written.
const HTTP_SERVER_CLIENT_TIMEOUT: StdDuration = StdDuration::from_secs(30);
/// How long `close` waits for an operation in progress on the same stream
/// to hand the stream back before it shuts the socket down under it.
const PROTOCOL_CLOSE_WAIT: StdDuration = StdDuration::from_secs(5);
const MIN_SUPERVISOR_RESTART_BACKOFF: StdDuration = StdDuration::from_millis(10);
const TASK_GROUP_CLEANUP_PROBE_TIMEOUT: StdDuration = StdDuration::from_millis(1);
/// While every worker is busy, a worker checks its own stealable inbox this
/// often, and admits a child that has waited `QUEUED_CHILD_STARVATION_AGE`,
/// so queued children are not starved by long-running tasks.
const READY_TURNS_PER_INBOX_ADMISSION: u32 = 61;
/// How long a queued child may wait while every worker is busy before its
/// own worker runs it alongside its other tasks, and how often a worker may
/// do so. Deferring admission lets a free carrier take the child's stack
/// before it starts. An expired slice admits work sooner.
const QUEUED_CHILD_STARVATION_AGE: StdDuration = StdDuration::from_millis(100);
/// How long a worker's newest child waits before another worker may take
/// it. Its own worker normally admits it within microseconds, when the
/// parent next yields; one that has not by then is likely blocked.
const NEWEST_CHILD_STEAL_AGE: StdDuration = StdDuration::from_micros(20);
/// How long an older queued child waits before another worker may take it.
/// Its own worker usually starts it within microseconds when its tasks
/// block, which keeps chatty tasks such as queue pipeline stages together;
/// a child whose worker stays busy for longer moves to an idle worker.
const QUEUED_CHILD_STEAL_AGE: StdDuration = StdDuration::from_micros(250);
/// How long an idle worker spins before it blocks in its poller. A queue
/// hand-off from another worker usually lands within it, so the worker
/// skips a sleep and its sender the wake syscall.
const WORKER_IDLE_SPIN: StdDuration = StdDuration::from_micros(50);

const READY_TURNS_PER_LOCAL_REACTOR_POLL: u32 = 64;
const READY_TURNS_PER_IO_REACTOR_POLL: u32 = 256;

#[derive(Clone)]
struct RuntimeSchedulerRegistration {
    recv_channels: Vec<ChannelValue>,
    ignore_closed_recv_channels: bool,
    send_channels: Vec<ChannelValue>,
    task_waits: Vec<TaskValue>,
    deadline: Option<Instant>,
    cancellation: Option<CancellationContext>,
    waiter: Arc<RuntimeSchedulerWaiter>,
}

struct RuntimeSchedulerWaiter {
    state: Mutex<Option<RuntimeSchedulerWakeReason>>,
    ready: Condvar,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeSchedulerWakeReason {
    Ready,
    TimedOut,
    Cancelled,
}

struct RuntimeSchedulerState {
    registrations: BTreeMap<u64, RuntimeSchedulerRegistration>,
}

struct RuntimeScheduler {
    state: Mutex<RuntimeSchedulerState>,
    ready: Condvar,
    next_id: AtomicU64,
    /// `state.registrations.len()`, readable without the lock, so a queue
    /// operation with no thread waiting skips the lock and the wake.
    registered: AtomicUsize,
}

static RUNTIME_SCHEDULER: OnceLock<Arc<RuntimeScheduler>> = OnceLock::new();

type BlockingIoJob = Box<dyn FnOnce() + Send + 'static>;
#[cfg(test)]
type BlockingIoWorkerEntry = Box<dyn FnOnce() + Send + 'static>;
type ProtocolStepJob = Box<dyn FnOnce() + Send + 'static>;

struct JsonCodecJob {
    operation: Box<dyn FnOnce() -> std::result::Result<JsonValue, JsonCodecError> + Send + 'static>,
    result: Arc<Mutex<Option<std::result::Result<JsonValue, JsonCodecServiceError>>>>,
    completion: ChannelValue,
}

struct BlockingIoAdmissionWaiter {
    id: u64,
    job: Option<BlockingIoJob>,
    deadline: Option<Instant>,
    cancellation: Option<CancellationContext>,
    outcome: Arc<Mutex<Option<BlockingIoAdmissionOutcome>>>,
    completion: ChannelValue,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BlockingIoAdmissionOutcome {
    Accepted,
    TimedOut,
    Cancelled,
}

struct BlockingIoPoolState {
    queue: VecDeque<BlockingIoJob>,
    admission_waiters: VecDeque<BlockingIoAdmissionWaiter>,
    next_waiter_id: u64,
    active_jobs: usize,
    /// Workers waiting on `ready`. A worker that has just finished a job
    /// spins for [`BLOCKING_IO_WORKER_SPIN`] before it counts here, and a
    /// job queued meanwhile needs no wake-up call.
    sleeping_workers: usize,
    shutting_down: bool,
}

/// How long an idle blocking-I/O worker keeps checking the queue before it
/// sleeps. A program that makes file calls one after another queues the
/// next within a few microseconds, so the worker takes it without the
/// sleep and wake-up system calls on both sides.
const BLOCKING_IO_WORKER_SPIN: StdDuration = StdDuration::from_micros(50);

/// How long a task that handed a call to the blocking pool checks for the
/// result before it parks. Most local file calls finish within it. The
/// task yields between checks, so other ready tasks on its worker run.
const BLOCKING_IO_RESULT_POLL: StdDuration = StdDuration::from_micros(50);

enum BlockingIoPoolInitialization {
    NotStarted,
    #[allow(dead_code)] // Production workers are process-lifetime; tests join these handles.
    Started(Vec<thread::JoinHandle<()>>),
    Failed(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BlockingIoWorkerStartupState {
    Pending,
    Run,
    Stop,
}

struct BlockingIoWorkerStartupGate {
    state: Mutex<BlockingIoWorkerStartupState>,
    ready: Condvar,
}

struct BlockingIoPool {
    config: BlockingIoPoolConfig,
    state: Mutex<BlockingIoPoolState>,
    ready: Condvar,
    idle: Condvar,
    initialization: Mutex<BlockingIoPoolInitialization>,
}

#[cfg(test)]
thread_local! {
    static AFTER_BLOCKING_IO_ADMISSION_REGISTER_HOOK: RefCell<Option<Box<dyn FnOnce()>>> =
        const { RefCell::new(None) };
}

#[cfg(test)]
fn install_after_blocking_io_admission_register_hook(hook: impl FnOnce() + 'static) {
    AFTER_BLOCKING_IO_ADMISSION_REGISTER_HOOK.with(|slot| {
        assert!(
            slot.borrow_mut().replace(Box::new(hook)).is_none(),
            "blocking-I/O admission hook already installed"
        );
    });
}

struct ProtocolStepPool {
    queue: Mutex<VecDeque<ProtocolStepJob>>,
    ready: Condvar,
}

struct JsonCodecPoolState {
    queue: VecDeque<JsonCodecJob>,
    in_flight: usize,
}

struct JsonCodecPool {
    state: Mutex<JsonCodecPoolState>,
    ready: Condvar,
    available: Condvar,
    availability_signal: ChannelValue,
    capacity: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunOutput {
    pub value: Value,
    pub stdout: String,
}

pub fn cast_numeric_value(value: Value, target: &Type, span: Option<Span>) -> Result<Value> {
    fn render_target_error(span: Option<Span>, message: String) -> Diagnostic {
        match span {
            Some(span) => Diagnostic::at(span, message),
            None => Diagnostic::new(message),
        }
    }

    fn render_source_type(value: &Value) -> String {
        match value {
            Value::Union(union) => union.union_type.to_string(),
            Value::TraitObject(object) => object.held.to_string(),
            Value::Int(_) | Value::Float(_) => {
                unreachable!("numeric source types are handled before render_source_type")
            }
            Value::Bool(_) => "bool".to_string(),
            Value::String(_) => "str".to_string(),
            Value::Tuple(_) => "tuple".to_string(),
            Value::Vec(_) => "list".to_string(),
            Value::Array(_) => "Array".to_string(),
            Value::Set(_) => "set".to_string(),
            Value::Map(_) => "dict".to_string(),
            Value::Duration(_) => "Duration".to_string(),
            Value::Rng(_) => "random.Rng".to_string(),
            Value::CollectionStore(_) => "collections.__Store".to_string(),
            Value::Generator(_) => "iter.GeneratorHandle".to_string(),
            Value::Range(_) => "Range".to_string(),
            Value::ModuleNamespace(namespace) => format!("module {}", namespace.path),
            Value::Function(function) => function.signature.to_string(),
            Value::Unit => "None".to_string(),
            Value::FfiHandle(handle) => handle.type_name().to_string(),
            Value::Instance(instance) => {
                nominal_runtime_base_name(&instance.class_name).to_string()
            }
            Value::EnumVariant(variant) => {
                nominal_runtime_base_name(&variant.enum_name).to_string()
            }
            Value::Channel(_) => "Queue".to_string(),
            Value::Task(_) => "Task".to_string(),
            Value::TaskGroup(_) => "TaskGroup".to_string(),
            Value::File(_) => "fs.File".to_string(),
            Value::TcpListener(_) => "net.TcpListener".to_string(),
            Value::TcpStream(_) => "net.TcpStream".to_string(),
            Value::UdpSocket(_) => "net.UdpSocket".to_string(),
            Value::UdpDatagram(_) => "net.UdpDatagram".to_string(),
            Value::HttpListener(_) => "net.HttpListener".to_string(),
            Value::HttpExchange(_) => "net.HttpExchange".to_string(),
            Value::HttpResponse(_) => "http.Stream".to_string(),
            Value::Tensor(_) => "tensor.Node".to_string(),
            Value::Sync(handle) => handle.type_name().to_string(),
            Value::WebSocketListener(_) => "net.WebSocketListener".to_string(),
            Value::WebSocket(_) => "net.WebSocket".to_string(),
            Value::ProcessChild(_) => "process.Child".to_string(),
            Value::ProcessPipe(_) => "process.Pipe".to_string(),
            Value::ProcessCompleted(_) => "process.Completed".to_string(),
            Value::ProcessSupervisor(_) => "process.Supervisor".to_string(),
            Value::UnixListener(_) => "net.UnixListener".to_string(),
            Value::UnixStream(_) => "net.UnixStream".to_string(),
            Value::TlsListener(_) => "net.TlsListener".to_string(),
            Value::TlsStream(_) => "net.TlsStream".to_string(),
        }
    }

    match value {
        Value::Int(value) => {
            if let Some(bounds) = aura_core::integer::integer_type_bounds(target) {
                if !value.fits_bounds(bounds) {
                    return Err(render_target_error(
                        span,
                        format!("integer value `{}` does not fit in `{}`", value, target),
                    ));
                }
                let value = IntegerKind::from_runtime_type_name(&target.to_string())
                    .and_then(|kind| value.with_runtime_kind(kind))
                    .expect("validated integer values should fit their target runtime kind");
                return Ok(Value::Int(value));
            }
            match target {
                Type::Named(name, args) if args.is_empty() && name == "float32" => {
                    let float = value.to_exact_f32().ok_or_else(|| {
                        render_target_error(
                            span,
                            format!(
                                "integer value `{}` cannot be represented exactly as `float32`",
                                value
                            ),
                        )
                    })?;
                    Ok(Value::Float(float as f64))
                }
                Type::Named(name, args) if args.is_empty() && name == "float64" => {
                    let float = value.to_exact_f64().ok_or_else(|| {
                        render_target_error(
                            span,
                            format!(
                                "integer value `{}` cannot be represented exactly as `float64`",
                                value
                            ),
                        )
                    })?;
                    Ok(Value::Float(float))
                }
                _ => Err(render_target_error(
                    span,
                    format!(
                        "casts are only supported between numeric types, found `integer` and `{}`",
                        target
                    ),
                )),
            }
        }
        Value::Float(value) => {
            if let Some(bounds) = aura_core::integer::integer_type_bounds(target) {
                if !value.is_finite() {
                    return Err(render_target_error(
                        span,
                        format!("cannot cast non-finite float to `{}`", target),
                    ));
                }
                let truncated = value.trunc();
                // The first excluded integer is a power of two, exactly representable
                // as a float even when the inclusive maximum rounds up to it.
                let coerced = match bounds {
                    IntegerBounds::Signed { min, max } => {
                        if truncated < min as f64 || truncated >= max as f64 + 1.0 {
                            return Err(render_target_error(
                                span,
                                format!(
                                    "integer value `{:.0}` does not fit in `{}`",
                                    truncated, target
                                ),
                            ));
                        }
                        IntegerValue::from_signed(truncated as i128)
                    }
                    IntegerBounds::Unsigned { max } => {
                        if truncated < 0.0 || truncated >= max as f64 + 1.0 {
                            return Err(render_target_error(
                                span,
                                format!(
                                    "integer value `{:.0}` does not fit in `{}`",
                                    truncated, target
                                ),
                            ));
                        }
                        IntegerValue::from_literal(truncated as u128)
                    }
                };
                if !coerced.fits_bounds(bounds) {
                    return Err(render_target_error(
                        span,
                        format!("integer value `{}` does not fit in `{}`", coerced, target),
                    ));
                }
                let coerced = IntegerKind::from_runtime_type_name(&target.to_string())
                    .and_then(|kind| coerced.with_runtime_kind(kind))
                    .expect("validated integer values should fit their target runtime kind");
                return Ok(Value::Int(coerced));
            }
            match target {
                Type::Named(name, args) if args.is_empty() && name == "float32" => {
                    Ok(Value::Float((value as f32) as f64))
                }
                Type::Named(name, args) if args.is_empty() && name == "float64" => {
                    Ok(Value::Float(value))
                }
                _ => Err(render_target_error(
                    span,
                    format!(
                        "casts are only supported between numeric types, found `float64` and `{}`",
                        target
                    ),
                )),
            }
        }
        other => Err(render_target_error(
            span,
            format!(
                "casts are only supported between numeric types, found `{}` and `{}`",
                render_source_type(&other),
                target
            ),
        )),
    }
}

impl fmt::Debug for ChannelValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChannelValue(..)")
    }
}

impl fmt::Debug for RngValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RngValue(..)")
    }
}

impl fmt::Debug for TaskValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TaskValue(..)")
    }
}

impl fmt::Debug for TaskGroupValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TaskGroupValue(..)")
    }
}

impl fmt::Debug for FileValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FileValue(..)")
    }
}

impl fmt::Debug for TcpListenerValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TcpListenerValue(..)")
    }
}

impl fmt::Debug for TcpStreamValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TcpStreamValue(..)")
    }
}

impl fmt::Debug for UdpSocketValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UdpSocketValue(..)")
    }
}

impl fmt::Debug for HttpListenerValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HttpListenerValue(..)")
    }
}

impl fmt::Debug for HttpExchangeValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HttpExchangeValue(..)")
    }
}

impl fmt::Debug for WebSocketListenerValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebSocketListenerValue(..)")
    }
}

impl fmt::Debug for WebSocketValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WebSocketValue(..)")
    }
}

impl fmt::Debug for ProcessChildValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProcessChildValue(..)")
    }
}

impl fmt::Debug for ProcessPipeValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProcessPipeValue(..)")
    }
}

impl fmt::Debug for ProcessCompletedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProcessCompletedValue(..)")
    }
}

impl fmt::Debug for ProcessSupervisorValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProcessSupervisorValue(..)")
    }
}

impl fmt::Debug for UnixListenerValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UnixListenerValue(..)")
    }
}

impl fmt::Debug for UnixStreamValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UnixStreamValue(..)")
    }
}

impl fmt::Debug for TlsListenerValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TlsListenerValue(..)")
    }
}

impl fmt::Debug for TlsStreamValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TlsStreamValue(..)")
    }
}

impl PartialEq for ChannelValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for RngValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for TaskValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for TaskGroupValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for FileValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for TcpListenerValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for TcpStreamValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for UdpSocketValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for HttpListenerValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for HttpExchangeValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for WebSocketListenerValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for WebSocketValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for ProcessChildValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for ProcessPipeValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for ProcessCompletedValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for ProcessSupervisorValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for UnixListenerValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for UnixStreamValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for TlsListenerValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialEq for TlsStreamValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

fn lock_mutex<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Locks `mutex` when no other thread holds it.
fn try_lock_mutex<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

fn wait_condvar<'a, T>(condvar: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    match condvar.wait(guard) {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn wait_timeout_condvar<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: StdDuration,
) -> (MutexGuard<'a, T>, bool) {
    let (guard, timeout_result) = match condvar.wait_timeout(guard, timeout) {
        Ok(result) => result,
        Err(poisoned) => poisoned.into_inner(),
    };
    (guard, timeout_result.timed_out())
}

impl RuntimeSchedulerWaiter {
    fn finish(&self, reason: RuntimeSchedulerWakeReason) {
        let mut state = lock_mutex(&self.state);
        if state.is_none() {
            *state = Some(reason);
            self.ready.notify_all();
        }
    }

    fn wait(&self) -> RuntimeSchedulerWakeReason {
        let mut state = lock_mutex(&self.state);
        loop {
            if let Some(reason) = *state {
                return reason;
            }
            state = wait_condvar(&self.ready, state);
        }
    }
}

struct RuntimeSchedulerHandle {
    id: u64,
    waiter: Arc<RuntimeSchedulerWaiter>,
    scheduler: Arc<RuntimeScheduler>,
}

impl RuntimeSchedulerHandle {
    fn wait(&self) -> RuntimeSchedulerWakeReason {
        self.waiter.wait()
    }
}

impl Drop for RuntimeSchedulerHandle {
    fn drop(&mut self) {
        self.scheduler.unregister(self.id);
    }
}

impl RuntimeScheduler {
    fn start() -> Arc<Self> {
        let scheduler = Arc::new(Self {
            state: Mutex::new(RuntimeSchedulerState {
                registrations: BTreeMap::new(),
            }),
            ready: Condvar::new(),
            next_id: AtomicU64::new(1),
            registered: AtomicUsize::new(0),
        });
        let worker = scheduler.clone();
        std::thread::spawn(move || worker.run());
        scheduler
    }

    fn register(
        &self,
        recv_channels: Vec<ChannelValue>,
        ignore_closed_recv_channels: bool,
        send_channels: Vec<ChannelValue>,
        task_waits: Vec<TaskValue>,
        deadline: Option<Instant>,
        cancellation: Option<CancellationContext>,
    ) -> RuntimeSchedulerHandle {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let waiter = Arc::new(RuntimeSchedulerWaiter {
            state: Mutex::new(None),
            ready: Condvar::new(),
        });
        let registration = RuntimeSchedulerRegistration {
            recv_channels,
            ignore_closed_recv_channels,
            send_channels,
            task_waits,
            deadline,
            cancellation,
            waiter: waiter.clone(),
        };
        let mut state = lock_mutex(&self.state);
        state.registrations.insert(id, registration);
        self.registered
            .store(state.registrations.len(), Ordering::SeqCst);
        drop(state);
        self.ready.notify_all();
        RuntimeSchedulerHandle {
            id,
            waiter,
            scheduler: runtime_scheduler().clone(),
        }
    }

    fn unregister(&self, id: u64) {
        let mut state = lock_mutex(&self.state);
        if state.registrations.remove(&id).is_some() {
            self.registered
                .store(state.registrations.len(), Ordering::SeqCst);
            self.ready.notify_all();
        }
    }

    fn notify(&self) {
        // A registration's first readiness check runs after it is counted,
        // under locks the notifying change also takes, so a change the
        // count misses is one that check sees.
        if self.registered.load(Ordering::SeqCst) == 0 {
            return;
        }
        let state = lock_mutex(&self.state);
        self.ready.notify_all();
        drop(state);
    }

    fn run(self: Arc<Self>) {
        loop {
            let mut state = lock_mutex(&self.state);
            while state.registrations.is_empty() {
                state = wait_condvar(&self.ready, state);
            }

            let mut finished = Vec::new();
            let mut next_deadline = None;
            let now = Instant::now();
            for (id, registration) in &state.registrations {
                if registration
                    .cancellation
                    .as_ref()
                    .is_some_and(CancellationContext::is_cancelled)
                {
                    registration
                        .waiter
                        .finish(RuntimeSchedulerWakeReason::Cancelled);
                    finished.push(*id);
                    continue;
                }

                if registration.recv_channels.iter().any(|channel| {
                    channel.is_ready_for_scheduler_recv(registration.ignore_closed_recv_channels)
                }) || registration
                    .send_channels
                    .iter()
                    .any(ChannelValue::is_ready_for_scheduler_send)
                    || registration.task_waits.iter().any(TaskValue::is_completed)
                {
                    registration
                        .waiter
                        .finish(RuntimeSchedulerWakeReason::Ready);
                    finished.push(*id);
                    continue;
                }

                if let Some(deadline) = registration.deadline {
                    if now >= deadline {
                        registration
                            .waiter
                            .finish(RuntimeSchedulerWakeReason::TimedOut);
                        finished.push(*id);
                        continue;
                    }
                    next_deadline = Some(match next_deadline {
                        Some(current) => std::cmp::min(current, deadline),
                        None => deadline,
                    });
                }
            }

            for id in finished {
                state.registrations.remove(&id);
            }
            self.registered
                .store(state.registrations.len(), Ordering::SeqCst);

            if state.registrations.is_empty() {
                continue;
            }

            state = if let Some(deadline) = next_deadline {
                let now = Instant::now();
                let timeout = deadline.saturating_duration_since(now);
                wait_timeout_condvar(&self.ready, state, timeout).0
            } else {
                wait_condvar(&self.ready, state)
            };
            drop(state);
        }
    }
}

fn runtime_scheduler() -> &'static Arc<RuntimeScheduler> {
    RUNTIME_SCHEDULER.get_or_init(RuntimeScheduler::start)
}

fn reactor_failure_diagnostic(operation: &str, error: io::Error) -> Diagnostic {
    Diagnostic::new(format!(
        "Aura runtime reactor failed while {operation}: {error}"
    ))
}

fn notify_runtime_scheduler_if_started() {
    if let Some(scheduler) = RUNTIME_SCHEDULER.get() {
        scheduler.notify();
    }
}

#[derive(Debug)]
struct BlockingIoPoolStartupError {
    message: String,
}

impl fmt::Display for BlockingIoPoolStartupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "AU4006: {}", self.message)
    }
}

impl std::error::Error for BlockingIoPoolStartupError {}

impl BlockingIoWorkerStartupGate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(BlockingIoWorkerStartupState::Pending),
            ready: Condvar::new(),
        })
    }

    fn wait(&self) -> bool {
        let mut state = lock_mutex(&self.state);
        while *state == BlockingIoWorkerStartupState::Pending {
            state = wait_condvar(&self.ready, state);
        }
        *state == BlockingIoWorkerStartupState::Run
    }

    fn finish(&self, state: BlockingIoWorkerStartupState) {
        *lock_mutex(&self.state) = state;
        self.ready.notify_all();
    }
}

impl BlockingIoPool {
    fn new(config: BlockingIoPoolConfig) -> Arc<Self> {
        Arc::new(Self {
            config,
            state: Mutex::new(BlockingIoPoolState {
                queue: VecDeque::new(),
                admission_waiters: VecDeque::new(),
                next_waiter_id: 0,
                active_jobs: 0,
                sleeping_workers: 0,
                shutting_down: false,
            }),
            ready: Condvar::new(),
            idle: Condvar::new(),
            initialization: Mutex::new(BlockingIoPoolInitialization::NotStarted),
        })
    }

    fn startup_error(message: String) -> io::Error {
        io::Error::other(BlockingIoPoolStartupError { message })
    }

    fn ensure_started_with<F>(self: &Arc<Self>, spawner: &F) -> io::Result<()>
    where
        F: Fn(
            usize,
            String,
            Box<dyn FnOnce() + Send + 'static>,
        ) -> io::Result<thread::JoinHandle<()>>,
    {
        let mut initialization = lock_mutex(&self.initialization);
        match &*initialization {
            BlockingIoPoolInitialization::Started(_) => return Ok(()),
            BlockingIoPoolInitialization::Failed(message) => {
                return Err(Self::startup_error(message.clone()));
            }
            BlockingIoPoolInitialization::NotStarted => {}
        }

        let startup_gate = BlockingIoWorkerStartupGate::new();
        let mut workers = Vec::new();
        if let Err(error) = workers.try_reserve_exact(self.config.worker_count) {
            let message = format!(
                "failed to reserve blocking-I/O worker handles for {} workers: {error}",
                self.config.worker_count
            );
            *initialization = BlockingIoPoolInitialization::Failed(message.clone());
            return Err(Self::startup_error(message));
        }
        for worker_index in 0..self.config.worker_count {
            let worker = self.clone();
            let worker_gate = startup_gate.clone();
            let entry: Box<dyn FnOnce() + Send + 'static> = Box::new(move || {
                if worker_gate.wait() {
                    worker.run();
                }
            });
            let name = format!("aura-blocking-io-{worker_index}");
            match spawner(worker_index, name, entry) {
                Ok(handle) => workers.push(handle),
                Err(error) => {
                    let message =
                        format!("failed to create blocking-I/O worker {worker_index}: {error}");
                    startup_gate.finish(BlockingIoWorkerStartupState::Stop);
                    for worker in workers {
                        let _ = worker.join();
                    }
                    *initialization = BlockingIoPoolInitialization::Failed(message.clone());
                    return Err(Self::startup_error(message));
                }
            }
        }
        *initialization = BlockingIoPoolInitialization::Started(workers);
        startup_gate.finish(BlockingIoWorkerStartupState::Run);
        Ok(())
    }

    fn finish_admission_waiter(
        waiter: &BlockingIoAdmissionWaiter,
        outcome: BlockingIoAdmissionOutcome,
    ) {
        *lock_mutex(&waiter.outcome) = Some(outcome);
    }

    fn signal_admission_waiter(waiter: BlockingIoAdmissionWaiter) {
        let _ = waiter.completion.send(Value::Unit);
        waiter.completion.close();
    }

    fn fill_available_admission_slots_locked(
        &self,
        state: &mut BlockingIoPoolState,
    ) -> Vec<BlockingIoAdmissionWaiter> {
        let Some(capacity) = self.config.queue_capacity else {
            debug_assert!(state.admission_waiters.is_empty());
            return Vec::new();
        };
        let mut finished = Vec::new();
        while state.queue.len() < capacity {
            let Some(mut waiter) = state.admission_waiters.pop_front() else {
                break;
            };
            let outcome = if waiter
                .cancellation
                .as_ref()
                .is_some_and(CancellationContext::is_cancelled)
            {
                BlockingIoAdmissionOutcome::Cancelled
            } else if waiter
                .deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                BlockingIoAdmissionOutcome::TimedOut
            } else {
                state.queue.push_back(
                    waiter
                        .job
                        .take()
                        .expect("a live blocking-I/O admission waiter owns one job"),
                );
                BlockingIoAdmissionOutcome::Accepted
            };
            Self::finish_admission_waiter(&waiter, outcome);
            finished.push(waiter);
        }
        finished
    }

    fn run(self: Arc<Self>) {
        loop {
            let (job, finished_waiters) = {
                let mut state = lock_mutex(&self.state);
                let mut spun = false;
                loop {
                    if let Some(job) = state.queue.pop_front() {
                        state.active_jobs += 1;
                        let finished = self.fill_available_admission_slots_locked(&mut state);
                        // Jobs left behind, or moved in from admission, need
                        // a worker of their own.
                        if !state.queue.is_empty() && state.sleeping_workers > 0 {
                            self.ready.notify_one();
                        }
                        break (job, finished);
                    }
                    if state.shutting_down {
                        return;
                    }
                    if !spun {
                        spun = true;
                        drop(state);
                        self.spin_until_queued();
                        state = lock_mutex(&self.state);
                        continue;
                    }
                    state.sleeping_workers += 1;
                    state = wait_condvar(&self.ready, state);
                    state.sleeping_workers -= 1;
                    spun = false;
                }
            };
            for waiter in finished_waiters {
                Self::signal_admission_waiter(waiter);
            }
            let _ = panic::catch_unwind(AssertUnwindSafe(job));
            let mut state = lock_mutex(&self.state);
            state.active_jobs = state
                .active_jobs
                .checked_sub(1)
                .expect("each running blocking-I/O job owns one active slot");
            if state.active_jobs == 0
                && state.queue.is_empty()
                && state.admission_waiters.is_empty()
            {
                self.idle.notify_all();
            }
        }
    }

    /// Waits up to [`BLOCKING_IO_WORKER_SPIN`] for a job or shutdown without
    /// sleeping. Contended checks are skipped rather than waited for.
    fn spin_until_queued(&self) {
        let start = Instant::now();
        while start.elapsed() < BLOCKING_IO_WORKER_SPIN {
            if try_lock_mutex(&self.state)
                .is_some_and(|state| !state.queue.is_empty() || state.shutting_down)
            {
                return;
            }
            std::hint::spin_loop();
        }
    }

    fn submit(
        self: &Arc<Self>,
        job: BlockingIoJob,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        self.submit_with_spawner(job, deadline, cancellation, &|worker_index, name, entry| {
            thread::Builder::new()
                .name(name)
                .spawn(entry)
                .map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("worker {worker_index} could not start: {error}"),
                    )
                })
        })
    }

    fn submit_with_spawner<F>(
        self: &Arc<Self>,
        job: BlockingIoJob,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
        spawner: &F,
    ) -> io::Result<()>
    where
        F: Fn(
            usize,
            String,
            Box<dyn FnOnce() + Send + 'static>,
        ) -> io::Result<thread::JoinHandle<()>>,
    {
        check_deadline_and_cancellation(deadline, cancellation)?;
        self.ensure_started_with(spawner)?;
        check_deadline_and_cancellation(deadline, cancellation)?;

        let Some(capacity) = self.config.queue_capacity else {
            let mut state = lock_mutex(&self.state);
            check_deadline_and_cancellation(deadline, cancellation)?;
            if state.shutting_down {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "blocking-I/O pool is shutting down",
                ));
            }
            state.queue.push_back(job);
            let wake = state.sleeping_workers > 0;
            drop(state);
            if wake {
                self.ready.notify_one();
            }
            return Ok(());
        };

        let completion = ChannelValue::host_completion();
        let outcome = Arc::new(Mutex::new(None));
        let waiter_id;
        {
            let mut state = lock_mutex(&self.state);
            check_deadline_and_cancellation(deadline, cancellation)?;
            if state.shutting_down {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "blocking-I/O pool is shutting down",
                ));
            }
            if state.admission_waiters.is_empty() && state.queue.len() < capacity {
                state.queue.push_back(job);
                let wake = state.sleeping_workers > 0;
                drop(state);
                if wake {
                    self.ready.notify_one();
                }
                return Ok(());
            }
            waiter_id = state.next_waiter_id;
            state.next_waiter_id = state.next_waiter_id.wrapping_add(1);
            state
                .admission_waiters
                .push_back(BlockingIoAdmissionWaiter {
                    id: waiter_id,
                    job: Some(job),
                    deadline,
                    cancellation: cancellation.cloned(),
                    outcome: outcome.clone(),
                    completion: completion.clone(),
                });
            #[cfg(test)]
            AFTER_BLOCKING_IO_ADMISSION_REGISTER_HOOK.with(|hook| {
                if let Some(hook) = hook.borrow_mut().take() {
                    hook();
                }
            });
        }
        self.ready.notify_all();

        let wake = completion.recv_result_with_deadline(deadline, cancellation);
        let removal_outcome = match wake {
            RecvValueResult::TimedOut => Some(BlockingIoAdmissionOutcome::TimedOut),
            RecvValueResult::Cancelled => Some(BlockingIoAdmissionOutcome::Cancelled),
            RecvValueResult::Value(_) | RecvValueResult::Closed => None,
        };
        if let Some(removal_outcome) = removal_outcome {
            let mut removed = None;
            let mut state = lock_mutex(&self.state);
            if let Some(position) = state
                .admission_waiters
                .iter()
                .position(|waiter| waiter.id == waiter_id)
            {
                let waiter = state
                    .admission_waiters
                    .remove(position)
                    .expect("the located blocking-I/O waiter should remain present");
                Self::finish_admission_waiter(&waiter, removal_outcome);
                removed = Some(waiter);
            }
            drop(state);
            if let Some(waiter) = removed {
                Self::signal_admission_waiter(waiter);
            }
            self.ready.notify_all();
        }

        let result = match lock_mutex(&outcome)
            .expect("every completed blocking-I/O admission has one outcome")
        {
            BlockingIoAdmissionOutcome::Accepted => Ok(()),
            BlockingIoAdmissionOutcome::TimedOut => Err(timeout_resource_error()),
            BlockingIoAdmissionOutcome::Cancelled => Err(cancelled_resource_error()),
        };
        result
    }

    #[cfg(test)]
    fn worker_start_count(&self) -> usize {
        match &*lock_mutex(&self.initialization) {
            BlockingIoPoolInitialization::Started(workers) => workers.len(),
            BlockingIoPoolInitialization::NotStarted | BlockingIoPoolInitialization::Failed(_) => 0,
        }
    }

    #[cfg(test)]
    fn admission_waiter_count(&self) -> usize {
        lock_mutex(&self.state).admission_waiters.len()
    }

    #[cfg(test)]
    fn pending_job_count(&self) -> usize {
        lock_mutex(&self.state).queue.len()
    }

    #[cfg(test)]
    fn active_job_count(&self) -> usize {
        lock_mutex(&self.state).active_jobs
    }

    #[cfg(test)]
    fn wait_for_admission_waiters_for_test(&self, expected: usize) {
        let deadline = Instant::now() + StdDuration::from_secs(2);
        while self.admission_waiter_count() < expected {
            assert!(
                Instant::now() < deadline,
                "blocking-I/O admission waiter did not register"
            );
            thread::yield_now();
        }
    }

    #[cfg(test)]
    fn wait_until_idle_for_test(&self) {
        let mut state = lock_mutex(&self.state);
        while state.active_jobs != 0
            || !state.queue.is_empty()
            || !state.admission_waiters.is_empty()
        {
            state = wait_condvar(&self.idle, state);
        }
    }

    #[cfg(test)]
    fn shutdown_for_test(&self) {
        let waiters = {
            let mut state = lock_mutex(&self.state);
            state.shutting_down = true;
            let waiters: Vec<_> = state.admission_waiters.drain(..).collect();
            for waiter in &waiters {
                Self::finish_admission_waiter(waiter, BlockingIoAdmissionOutcome::Cancelled);
            }
            waiters
        };
        for waiter in waiters {
            Self::signal_admission_waiter(waiter);
        }
        self.ready.notify_all();
        let workers = {
            let mut initialization = lock_mutex(&self.initialization);
            match std::mem::replace(
                &mut *initialization,
                BlockingIoPoolInitialization::Failed("pool was shut down".to_string()),
            ) {
                BlockingIoPoolInitialization::Started(workers) => workers,
                BlockingIoPoolInitialization::NotStarted
                | BlockingIoPoolInitialization::Failed(_) => Vec::new(),
            }
        };
        for worker in workers {
            worker.join().expect("blocking-I/O test worker should stop");
        }
    }
}

fn blocking_io_pool() -> io::Result<&'static Arc<BlockingIoPool>> {
    static POOL: OnceLock<std::result::Result<Arc<BlockingIoPool>, String>> = OnceLock::new();
    match POOL.get_or_init(|| {
        blocking_io_pool_config()
            .map(BlockingIoPool::new)
            .map_err(|diagnostic| diagnostic.message)
    }) {
        Ok(pool) => Ok(pool),
        Err(message) => Err(BlockingIoPool::startup_error(message.clone())),
    }
}

const PROTOCOL_STEP_QUEUE_CAPACITY: usize = 64;
const PROTOCOL_STEP_WORKER_COUNT: usize = 2;
const PROTOCOL_STEP_WORKER_STACK_SIZE: usize = 2 * 1024 * 1024;

impl ProtocolStepPool {
    fn start() -> Arc<Self> {
        let pool = Arc::new(Self {
            queue: Mutex::new(VecDeque::with_capacity(PROTOCOL_STEP_QUEUE_CAPACITY)),
            ready: Condvar::new(),
        });
        for worker_index in 0..PROTOCOL_STEP_WORKER_COUNT {
            let worker = pool.clone();
            thread::Builder::new()
                .name(format!("aura-protocol-step-{worker_index}"))
                .stack_size(PROTOCOL_STEP_WORKER_STACK_SIZE)
                .spawn(move || worker.run())
                .expect("Aura protocol-step worker should start");
        }
        pool
    }

    fn run(self: Arc<Self>) {
        loop {
            let job = {
                let mut queue = lock_mutex(&self.queue);
                loop {
                    if let Some(job) = queue.pop_front() {
                        break job;
                    }
                    queue = wait_condvar(&self.ready, queue);
                }
            };
            job();
        }
    }

    fn try_submit(&self, job: ProtocolStepJob) -> std::result::Result<(), ProtocolStepJob> {
        let mut queue = lock_mutex(&self.queue);
        if queue.len() >= PROTOCOL_STEP_QUEUE_CAPACITY {
            return Err(job);
        }
        queue.push_back(job);
        drop(queue);
        self.ready.notify_one();
        Ok(())
    }
}

fn protocol_step_pool() -> &'static Arc<ProtocolStepPool> {
    // Runtime-global by design: the bounded service is shared by every
    // lightweight scheduler and its workers live until process exit.
    static POOL: OnceLock<Arc<ProtocolStepPool>> = OnceLock::new();
    POOL.get_or_init(ProtocolStepPool::start)
}

const JSON_CODEC_WORKER_COUNT: usize = 2;
const JSON_CODEC_IN_FLIGHT_CAPACITY: usize = JSON_CODEC_WORKER_COUNT;
const JSON_CODEC_WORKER_STACK_SIZE: usize = 2 * 1024 * 1024;

impl JsonCodecPool {
    fn start() -> Arc<Self> {
        Self::start_with_limits(JSON_CODEC_WORKER_COUNT, JSON_CODEC_IN_FLIGHT_CAPACITY)
    }

    fn start_with_limits(worker_count: usize, capacity: usize) -> Arc<Self> {
        let pool = Arc::new(Self {
            state: Mutex::new(JsonCodecPoolState {
                queue: VecDeque::with_capacity(capacity),
                in_flight: 0,
            }),
            ready: Condvar::new(),
            available: Condvar::new(),
            availability_signal: ChannelValue::with_capacity(capacity),
            capacity,
        });
        for worker_index in 0..worker_count {
            let worker = pool.clone();
            thread::Builder::new()
                .name(format!("aura-json-codec-{worker_index}"))
                .stack_size(JSON_CODEC_WORKER_STACK_SIZE)
                .spawn(move || worker.run())
                .expect("Aura JSON codec worker should start");
        }
        pool
    }

    fn run(self: Arc<Self>) {
        loop {
            let job = {
                let mut state = lock_mutex(&self.state);
                loop {
                    if let Some(job) = state.queue.pop_front() {
                        break job;
                    }
                    state = wait_condvar(&self.ready, state);
                }
            };
            let outcome = panic::catch_unwind(AssertUnwindSafe(job.operation))
                .map_err(|payload| JsonCodecServiceError::Panicked(task_panic_message(&*payload)))
                .and_then(|outcome| outcome.map_err(JsonCodecServiceError::Codec));
            *lock_mutex(&job.result) = Some(outcome);
            let _ = job.completion.send(Value::Unit);
            job.completion.close();
            let mut state = lock_mutex(&self.state);
            state.in_flight = state
                .in_flight
                .checked_sub(1)
                .expect("every JSON codec job owns one in-flight slot");
            drop(state);
            self.available.notify_one();
            let _ = self.availability_signal.try_send(Value::Unit);
        }
    }

    fn try_reserve(&self) -> bool {
        let mut state = lock_mutex(&self.state);
        if state.in_flight >= self.capacity {
            return false;
        }
        state.in_flight += 1;
        true
    }

    fn release_reservation(&self) {
        let mut state = lock_mutex(&self.state);
        state.in_flight = state
            .in_flight
            .checked_sub(1)
            .expect("released JSON codec reservations are in flight");
        drop(state);
        self.available.notify_one();
        let _ = self.availability_signal.try_send(Value::Unit);
    }

    fn submit_reserved(&self, job: JsonCodecJob) {
        let mut state = lock_mutex(&self.state);
        debug_assert!(state.queue.len() < self.capacity);
        state.queue.push_back(job);
        drop(state);
        self.ready.notify_one();
    }

    fn reserve_blocking(&self) {
        let mut state = lock_mutex(&self.state);
        while state.in_flight >= self.capacity {
            state = wait_condvar(&self.available, state);
        }
        state.in_flight += 1;
    }
}

fn json_codec_pool() -> &'static Arc<JsonCodecPool> {
    // Runtime-global by design: bounded codec workers are isolated from the
    // protocol and blocking-I/O services and live until process exit.
    static POOL: OnceLock<Arc<JsonCodecPool>> = OnceLock::new();
    POOL.get_or_init(JsonCodecPool::start)
}

pub fn wait_for_runtime_scheduler(
    recv_channels: Vec<ChannelValue>,
    ignore_closed_recv_channels: bool,
    send_channels: Vec<ChannelValue>,
    task_waits: Vec<TaskValue>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> RuntimeSchedulerWakeReason {
    if cancellation.is_some_and(CancellationContext::is_cancelled) {
        return RuntimeSchedulerWakeReason::Cancelled;
    }
    if recv_channels
        .iter()
        .any(|channel| channel.is_ready_for_scheduler_recv(ignore_closed_recv_channels))
        || send_channels
            .iter()
            .any(ChannelValue::is_ready_for_scheduler_send)
        || task_waits.iter().any(TaskValue::is_completed)
    {
        return RuntimeSchedulerWakeReason::Ready;
    }
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return RuntimeSchedulerWakeReason::TimedOut;
    }

    if let Some(reason) = yield_current_lightweight_wait(TaskWaitRegistration {
        recv_channels: recv_channels.clone(),
        ignore_closed_recv_channels,
        send_channels: send_channels.clone(),
        task_waits: task_waits.clone(),
        deadline,
        cancellation: cancellation.cloned(),
        fd_wait: None,
    }) {
        return reason;
    }

    runtime_scheduler()
        .register(
            recv_channels,
            ignore_closed_recv_channels,
            send_channels,
            task_waits,
            deadline,
            cancellation.cloned(),
        )
        .wait()
}

enum SelectRuntimeSource {
    Queue(ChannelValue),
    Task(TaskValue),
    Deadline(Instant),
}

enum ValidatedSelectRuntimeSource {
    Queue(ChannelValue),
    Task(TaskValue),
    Deadline(StdDuration),
}

#[cfg(test)]
thread_local! {
    static AFTER_SELECT_SOURCE_VALIDATION_HOOK: RefCell<Option<Box<dyn FnOnce()>>> =
        const { RefCell::new(None) };
    static AFTER_SELECT_QUEUE_COMMIT_HOOK: RefCell<Option<Box<dyn FnOnce()>>> =
        const { RefCell::new(None) };
}

#[cfg(test)]
pub fn install_after_select_source_validation_hook(hook: impl FnOnce() + 'static) {
    AFTER_SELECT_SOURCE_VALIDATION_HOOK.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "a select-source validation hook is already installed"
        );
        *slot.borrow_mut() = Some(Box::new(hook));
    });
}

#[cfg(test)]
pub fn install_after_select_queue_commit_hook(hook: impl FnOnce() + 'static) {
    AFTER_SELECT_QUEUE_COMMIT_HOOK.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "an after-select queue commit hook is already installed"
        );
        *slot.borrow_mut() = Some(Box::new(hook));
    });
}

fn select_runtime_error(message: impl Into<String>) -> Diagnostic {
    Diagnostic::coded("AU4001", message)
}

fn select_runtime_sources(values: Vec<Value>) -> Result<Vec<SelectRuntimeSource>> {
    #[cfg(test)]
    let after_validation_hook =
        AFTER_SELECT_SOURCE_VALIDATION_HOOK.with(|slot| slot.borrow_mut().take());
    if values.is_empty() {
        return Err(select_runtime_error(
            "select runtime requires at least one Queue, Task, or Duration source",
        ));
    }
    if i64::try_from(values.len()).is_err() {
        return Err(select_runtime_error(
            "select runtime source count exceeds the int64 outcome-index range",
        ));
    }

    let validated_sources = values
        .into_iter()
        .enumerate()
        .map(|(index, value)| match value {
            Value::Channel(channel) => Ok(ValidatedSelectRuntimeSource::Queue(channel)),
            Value::Task(task) => Ok(ValidatedSelectRuntimeSource::Task(task)),
            Value::Duration(nanoseconds) => {
                let duration = duration_to_host_timer(nanoseconds, "select deadline")
                    .map_err(|error| select_runtime_error(error.to_string()))?;
                Ok(ValidatedSelectRuntimeSource::Deadline(duration))
            }
            _ => Err(select_runtime_error(format!(
                "select source {index} must be a Queue, Task, or Duration"
            ))),
        })
        .collect::<Result<Vec<_>>>()?;

    #[cfg(test)]
    if let Some(hook) = after_validation_hook {
        hook();
    }

    let wait_started = Instant::now();
    validated_sources
        .into_iter()
        .map(|source| match source {
            ValidatedSelectRuntimeSource::Queue(channel) => Ok(SelectRuntimeSource::Queue(channel)),
            ValidatedSelectRuntimeSource::Task(task) => Ok(SelectRuntimeSource::Task(task)),
            ValidatedSelectRuntimeSource::Deadline(duration) => {
                { host_deadline_after(wait_started, duration).map(SelectRuntimeSource::Deadline) }
                    .ok_or_else(|| {
                        select_runtime_error("select deadline exceeds the host deadline range")
                    })
            }
        })
        .collect()
}

fn select_runtime_probe(
    sources: &[SelectRuntimeSource],
    cancellation: Option<&CancellationContext>,
) -> Option<Value> {
    if cancellation.is_some_and(CancellationContext::is_cancelled) {
        return Some(select_outcome_cancelled());
    }

    let now = Instant::now();
    for (index, source) in sources.iter().enumerate() {
        let index = i64::try_from(index).expect("select source count was validated");
        match source {
            SelectRuntimeSource::Queue(channel) => match channel.try_recv() {
                TryRecvResult::Value(value) => {
                    #[cfg(test)]
                    AFTER_SELECT_QUEUE_COMMIT_HOOK.with(|slot| {
                        if let Some(hook) = slot.borrow_mut().take() {
                            hook();
                        }
                    });
                    return Some(select_outcome_queue(index, queue_receive_item(value)));
                }
                TryRecvResult::Closed => {
                    #[cfg(test)]
                    AFTER_SELECT_QUEUE_COMMIT_HOOK.with(|slot| {
                        if let Some(hook) = slot.borrow_mut().take() {
                            hook();
                        }
                    });
                    return Some(select_outcome_queue(index, queue_receive_closed()));
                }
                TryRecvResult::Empty => {}
            },
            SelectRuntimeSource::Task(task) => match task.completed_result_observed() {
                Some(TaskExecutionResult::Ready(Ok(value))) => {
                    return Some(select_outcome_task(index, task_result_ready(value)));
                }
                Some(TaskExecutionResult::Ready(Err(error))) => {
                    return Some(select_outcome_task(index, task_result_error(error.message)));
                }
                Some(TaskExecutionResult::Cancelled) => {
                    return Some(select_outcome_task(index, task_result_cancelled()));
                }
                None => {}
            },
            SelectRuntimeSource::Deadline(deadline) if now >= *deadline => {
                return Some(select_outcome_deadline(index));
            }
            SelectRuntimeSource::Deadline(_) => {}
        }
    }
    None
}

/// Shared Phase 5.8 heterogeneous wait primitive used by the MIR and direct
/// adapters. Descriptors are already-evaluated source values in source order.
///
/// Validation and non-repeatable Task observation claims happen before any
/// readiness is observed. The wait itself is one persistent-reactor
/// registration; wakeups trigger cancellation-first, original-index
/// arbitration and never choose a winner directly.
pub fn select_runtime_values(
    values: Vec<Value>,
    cancellation: Option<&CancellationContext>,
) -> Result<Value> {
    let sources = select_runtime_sources(values)?;
    for source in &sources {
        if let SelectRuntimeSource::Task(task) = source {
            task.claim_result_observation()?;
        }
    }

    let recv_channels = sources
        .iter()
        .filter_map(|source| match source {
            SelectRuntimeSource::Queue(channel) => Some(channel.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let task_waits = sources
        .iter()
        .filter_map(|source| match source {
            SelectRuntimeSource::Task(task) => Some(task.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let deadline = sources.iter().filter_map(|source| match source {
        SelectRuntimeSource::Deadline(deadline) => Some(*deadline),
        _ => None,
    });
    let deadline = deadline.min();

    loop {
        if let Some(outcome) = select_runtime_probe(&sources, cancellation) {
            return Ok(outcome);
        }

        match wait_for_runtime_scheduler(
            recv_channels.clone(),
            false,
            Vec::new(),
            task_waits.clone(),
            deadline,
            cancellation,
        ) {
            RuntimeSchedulerWakeReason::Cancelled => return Ok(select_outcome_cancelled()),
            RuntimeSchedulerWakeReason::Ready | RuntimeSchedulerWakeReason::TimedOut => {}
        }
    }
}

pub fn sleep_with_runtime_scheduler(
    duration: StdDuration,
    cancellation: Option<&CancellationContext>,
) -> io::Result<RuntimeSchedulerWakeReason> {
    let deadline = deadline_from_timeout_labeled(Some(duration), "sleep duration")?;
    Ok(wait_for_runtime_scheduler(
        Vec::new(),
        false,
        Vec::new(),
        Vec::new(),
        deadline,
        cancellation,
    ))
}

thread_local! {
    static CURRENT_LIGHTWEIGHT_TASK_CONTEXT: RefCell<Option<Rc<LightweightTaskContext>>> =
        const { RefCell::new(None) };
    // The id of CURRENT_LIGHTWEIGHT_TASK_CONTEXT, kept beside it so the per-call
    // runtime state lookup reads one cell instead of cloning the context.
    static CURRENT_LIGHTWEIGHT_TASK_ID: Cell<Option<u64>> = const { Cell::new(None) };
    // One address the native runtime keeps for the current task, so its
    // per-call lookup reads one cell. Every change of task clears it.
    static CURRENT_LIGHTWEIGHT_TASK_NATIVE_SLOT: Cell<*mut ()> =
        const { Cell::new(std::ptr::null_mut()) };
    static CURRENT_LIGHTWEIGHT_TASK_CANCELLATION: std::cell::RefCell<Option<CancellationContext>> =
        const { std::cell::RefCell::new(None) };
    static CURRENT_LIGHTWEIGHT_TASK_EXIT: std::cell::RefCell<Option<TaskExecutionResult>> =
        const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    static AFTER_TASK_WAIT_SUBSCRIBE_HOOK: RefCell<Option<Box<dyn FnOnce()>>> =
        const { RefCell::new(None) };
    #[cfg(test)]
    static NEXT_TASK_WAIT_READY_ENQUEUE_PROBE: RefCell<Option<TaskWaitReadyEnqueueProbe>> =
        const { RefCell::new(None) };
    #[cfg(test)]
    static AFTER_TASK_GROUP_SEND_REACHABILITY_INITIAL_CHECK_HOOK:
        RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub fn install_after_task_group_send_reachability_initial_check_hook(
    hook: impl FnOnce() + 'static,
) {
    AFTER_TASK_GROUP_SEND_REACHABILITY_INITIAL_CHECK_HOOK.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "a task-group send-reachability hook is already installed"
        );
        *slot.borrow_mut() = Some(Box::new(hook));
    });
}

static LIGHTWEIGHT_TASK_PANIC_HOOK: Once = Once::new();

#[cfg(test)]
struct TaskWaitReadyEnqueueProbe {
    subscription: Option<ReactorSubscriptionKey>,
    counter: Arc<AtomicUsize>,
}

#[cfg(test)]
pub fn install_after_task_wait_subscribe_hook(hook: impl FnOnce() + 'static) {
    AFTER_TASK_WAIT_SUBSCRIBE_HOOK.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "a task-wait subscription race hook is already installed"
        );
        *slot.borrow_mut() = Some(Box::new(hook));
    });
}

#[cfg(test)]
pub fn install_next_task_wait_ready_enqueue_counter(counter: Arc<AtomicUsize>) {
    NEXT_TASK_WAIT_READY_ENQUEUE_PROBE.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "a task-wait ready-enqueue counter is already installed"
        );
        *slot.borrow_mut() = Some(TaskWaitReadyEnqueueProbe {
            subscription: None,
            counter,
        });
    });
}

#[cfg(test)]
pub fn clear_task_wait_ready_enqueue_counter() {
    NEXT_TASK_WAIT_READY_ENQUEUE_PROBE.with(|slot| {
        slot.borrow_mut().take();
    });
}

#[cfg(test)]
fn bind_task_wait_ready_enqueue_counter(subscription: ReactorSubscriptionKey) {
    NEXT_TASK_WAIT_READY_ENQUEUE_PROBE.with(|slot| {
        if let Some(probe) = slot.borrow_mut().as_mut() {
            probe.subscription.get_or_insert(subscription);
        }
    });
}

#[cfg(test)]
fn record_task_wait_ready_enqueue(subscription: ReactorSubscriptionKey) {
    NEXT_TASK_WAIT_READY_ENQUEUE_PROBE.with(|slot| {
        let slot = slot.borrow();
        if let Some(probe) = slot
            .as_ref()
            .filter(|probe| probe.subscription == Some(subscription))
        {
            probe.counter.fetch_add(1, Ordering::SeqCst);
        }
    });
}

struct LightweightTaskContextGuard {
    previous: Option<Rc<LightweightTaskContext>>,
    previous_cancellation: Option<CancellationContext>,
}

impl Drop for LightweightTaskContextGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        CURRENT_LIGHTWEIGHT_TASK_ID
            .with(|slot| slot.set(previous.as_ref().map(|context| context.task_id)));
        clear_current_task_native_slot();
        CURRENT_LIGHTWEIGHT_TASK_CONTEXT.with(|slot| *slot.borrow_mut() = previous);
        CURRENT_LIGHTWEIGHT_TASK_CANCELLATION
            .with(|slot| *slot.borrow_mut() = self.previous_cancellation.take());
    }
}

fn enter_lightweight_task_context(
    context: &Rc<LightweightTaskContext>,
) -> LightweightTaskContextGuard {
    let previous = CURRENT_LIGHTWEIGHT_TASK_CONTEXT.with(|slot| {
        let mut slot = slot.borrow_mut();
        let previous = slot.take();
        *slot = Some(context.clone());
        previous
    });
    CURRENT_LIGHTWEIGHT_TASK_ID.with(|slot| slot.set(Some(context.task_id)));
    clear_current_task_native_slot();
    let previous_cancellation = CURRENT_LIGHTWEIGHT_TASK_CANCELLATION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let previous = slot.clone();
        *slot = context.cancellation.clone();
        previous
    });
    LightweightTaskContextGuard {
        previous,
        previous_cancellation,
    }
}

fn with_current_lightweight_task_context<T>(
    f: impl FnOnce(&LightweightTaskContext) -> T,
) -> Option<T> {
    let context = CURRENT_LIGHTWEIGHT_TASK_CONTEXT.with(|slot| slot.borrow().clone());
    context.as_deref().map(f)
}

fn current_lightweight_task() -> Option<TaskValue> {
    with_current_lightweight_task_context(|context| context.task_state.upgrade())
        .flatten()
        .map(|inner| TaskValue { inner })
}

pub fn current_lightweight_task_cancellation() -> Option<CancellationContext> {
    CURRENT_LIGHTWEIGHT_TASK_CANCELLATION.with(|slot| slot.borrow().clone())
}

pub fn current_lightweight_task_id() -> Option<u64> {
    CURRENT_LIGHTWEIGHT_TASK_ID.with(Cell::get)
}

/// The address the native runtime stored for the current task, or null
/// after any change of task.
#[inline]
pub fn current_task_native_slot() -> *mut () {
    CURRENT_LIGHTWEIGHT_TASK_NATIVE_SLOT.with(Cell::get)
}

/// Stores the native runtime's address for the current task, until the
/// task changes.
pub fn set_current_task_native_slot(address: *mut ()) {
    CURRENT_LIGHTWEIGHT_TASK_NATIVE_SLOT.with(|slot| slot.set(address));
}

/// Forgets the native runtime's address for the current task.
pub fn clear_current_task_native_slot() {
    set_current_task_native_slot(std::ptr::null_mut());
}

#[cfg(test)]
pub fn current_lightweight_worker_index() -> Option<usize> {
    with_current_lightweight_task_context(|context| context.worker_index.get())
}

#[derive(Debug)]
pub struct TaskCancelledSignal;

/// Unwinds a native exit that trapped while the task's cleanups were
/// draining back to the drain, which goes on to the next exit. The trap that
/// started the drain stays primary.
#[derive(Debug)]
pub struct CleanupTrapSignal;

fn task_panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = payload.downcast_ref::<&'static str>() {
        (*message).to_string()
    } else {
        "task panicked with a non-string payload".to_string()
    }
}

fn install_lightweight_task_panic_hook() {
    LIGHTWEIGHT_TASK_PANIC_HOOK.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if info.payload().is::<TaskCancelledSignal>()
                || info.payload().is::<LightweightTaskFailureSignal>()
                || info.payload().is::<CleanupTrapSignal>()
            {
                return;
            }
            previous(info);
        }));
    });
}

fn finalize_task_execution<F>(entry: F) -> TaskExecutionResult
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic>,
{
    match panic::catch_unwind(AssertUnwindSafe(entry)) {
        Ok(result) => TaskExecutionResult::Ready(result),
        Err(payload) if payload.is::<TaskCancelledSignal>() => TaskExecutionResult::Cancelled,
        Err(payload) => match payload.downcast::<LightweightTaskFailureSignal>() {
            Ok(signal) => TaskExecutionResult::Ready(Err(signal.0)),
            Err(payload) => TaskExecutionResult::Ready(Err(Diagnostic::new(format!(
                "internal error: Aura task panicked: {}",
                task_panic_message(&*payload)
            )))),
        },
    }
}

#[path = "blocking_foreign.rs"]
mod blocking_foreign;
pub use blocking_foreign::run_blocking_foreign;

pub fn run_blocking_io<T, F>(
    operation: F,
    cancellation: Option<&CancellationContext>,
) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    run_blocking_io_with_deadline(operation, None, cancellation)
}

pub fn run_protocol_step<T, F>(operation: F) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    run_protocol_step_with_admission(operation, protocol_step_pool(), None, None)
}

fn run_protocol_step_with_admission<T, F>(
    operation: F,
    pool: &Arc<ProtocolStepPool>,
    admission_deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    check_deadline_and_cancellation(admission_deadline, cancellation)?;
    let completion = ChannelValue::host_completion();
    let result = Arc::new(Mutex::new(None::<io::Result<T>>));
    let result_slot = result.clone();
    let completion_signal = completion.clone();
    let mut job: ProtocolStepJob = Box::new(move || {
        let outcome = panic::catch_unwind(AssertUnwindSafe(operation)).unwrap_or_else(|payload| {
            Err(io::Error::other(format!(
                "protocol step panicked: {}",
                task_panic_message(&*payload)
            )))
        });
        *lock_mutex(&result_slot) = Some(outcome);
        let _ = completion_signal.send(Value::Unit);
        completion_signal.close();
    });

    loop {
        match pool.try_submit(job) {
            Ok(()) => break,
            Err(returned) => {
                job = returned;
                check_deadline_and_cancellation(admission_deadline, cancellation)?;
                if yield_now_current_lightweight_task().is_none() {
                    thread::yield_now();
                }
            }
        }
    }

    // Protocol state is moved into each bounded step. Always await that step,
    // even after cancellation or timeout, so callers can restore owned state
    // before consulting the reactor for the next readiness wait.
    match completion.recv_result_with_deadline(None, None) {
        RecvValueResult::Value(_) | RecvValueResult::Closed => {
            lock_mutex(&result).take().unwrap_or_else(|| {
                Err(io::Error::other(
                    "protocol step completed without returning a result",
                ))
            })
        }
        RecvValueResult::TimedOut | RecvValueResult::Cancelled => {
            unreachable!("protocol-step completion waits have no deadline or cancellation")
        }
    }
}

fn run_protocol_step_before<T, F>(
    operation: F,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    check_deadline_and_cancellation(deadline, cancellation)?;
    let result =
        run_protocol_step_with_admission(operation, protocol_step_pool(), deadline, cancellation)?;
    check_deadline_and_cancellation(deadline, cancellation)?;
    Ok(result)
}

fn run_protocol_state_step<S, T, F>(
    state: S,
    operation: F,
    admission_deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<(S, io::Result<T>)>
where
    S: Send + 'static,
    T: Send + 'static,
    F: FnOnce(&mut S) -> T + Send + 'static,
{
    run_protocol_state_step_on_pool(
        state,
        operation,
        protocol_step_pool(),
        admission_deadline,
        cancellation,
    )
}

fn run_protocol_state_step_on_pool<S, T, F>(
    state: S,
    operation: F,
    pool: &Arc<ProtocolStepPool>,
    admission_deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<(S, io::Result<T>)>
where
    S: Send + 'static,
    T: Send + 'static,
    F: FnOnce(&mut S) -> T + Send + 'static,
{
    let state = Arc::new(Mutex::new(Some(state)));
    let worker_state = state.clone();
    let result = run_protocol_step_with_admission(
        move || {
            let mut owned_state = lock_mutex(&worker_state)
                .take()
                .expect("protocol state should be present before its worker step");
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| operation(&mut owned_state)))
                .map_err(|payload| {
                    io::Error::other(format!(
                        "protocol state step panicked: {}",
                        task_panic_message(&*payload)
                    ))
                });
            *lock_mutex(&worker_state) = Some(owned_state);
            Ok(outcome)
        },
        pool,
        admission_deadline,
        cancellation,
    );
    let state = lock_mutex(&state)
        .take()
        .expect("protocol state should be restored after every worker outcome");
    Ok((
        state,
        match result {
            Ok(outcome) => outcome,
            Err(error) => Err(error),
        },
    ))
}

fn run_blocking_io_with_deadline<T, F>(
    operation: F,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    let pool = match blocking_io_pool() {
        Ok(pool) => pool,
        Err(error) => raise_blocking_io_pool_startup_failure(error),
    };
    if deadline.is_none() && current_task_is_the_only_task() {
        // No other task exists to run, wait or cancel while this one
        // blocks, so the job runs here: handing it to the pool would only
        // add a thread switch and a poll of the clock to the same wait.
        check_deadline_and_cancellation(None, cancellation)?;
        return run_blocking_io_job(operation);
    }
    run_blocking_io_with_deadline_on_pool(operation, deadline, cancellation, pool)
}

/// Whether the calling task is the only task its workers ever had.
fn current_task_is_the_only_task() -> bool {
    with_current_lightweight_task_context(|context| {
        context
            .workers
            .as_ref()
            .is_some_and(|workers| workers.started_tasks.load(Ordering::SeqCst) == 1)
    })
    .unwrap_or(false)
}

/// Runs a blocking-I/O job, reporting a panic in it as an error, as the
/// pool does.
fn run_blocking_io_job<T>(operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    panic::catch_unwind(AssertUnwindSafe(operation))
        .map_err(|payload| {
            io::Error::other(format!(
                "blocking I/O operation panicked: {}",
                task_panic_message(&*payload)
            ))
        })
        .and_then(|outcome| outcome)
}

/// Checks for a blocking-I/O result for up to [`BLOCKING_IO_RESULT_POLL`],
/// yielding to the worker's other ready tasks between checks, so a call
/// that finishes quickly returns without parking the task. `None` when the
/// call is still running, or the task was cancelled or ran out of time.
fn poll_blocking_io_result<T>(
    result: &Mutex<Option<io::Result<T>>>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> Option<io::Result<T>> {
    let start = Instant::now();
    loop {
        if let Some(outcome) = try_lock_mutex(result).and_then(|mut slot| slot.take()) {
            return Some(outcome);
        }
        if start.elapsed() >= BLOCKING_IO_RESULT_POLL
            || check_deadline_and_cancellation(deadline, cancellation).is_err()
        {
            return None;
        }
        if yield_now_current_lightweight_task().is_none() {
            std::hint::spin_loop();
        }
        // The pool's thread makes the result, so it is offered this
        // thread's processor between checks: where the two share one, a
        // check that only spins keeps the result from being made.
        std::thread::yield_now();
    }
}

fn raise_blocking_io_pool_startup_failure(error: io::Error) -> ! {
    let message = error
        .get_ref()
        .and_then(|source| source.downcast_ref::<BlockingIoPoolStartupError>())
        .map(|source| source.message.clone())
        .unwrap_or_else(|| format!("failed to initialize the blocking-I/O pool: {error}"));
    panic::panic_any(LightweightTaskFailureSignal(Diagnostic::coded(
        "AU4006", message,
    )));
}

fn preserve_blocking_io_submission_error(result: io::Result<()>) -> io::Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(error)
            if error
                .get_ref()
                .is_some_and(|source| source.is::<BlockingIoPoolStartupError>()) =>
        {
            raise_blocking_io_pool_startup_failure(error)
        }
        Err(error) => Err(error),
    }
}

pub fn catch_lightweight_task_failure<T>(operation: impl FnOnce() -> Result<T>) -> Result<T> {
    match panic::catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result,
        Err(payload) => match payload.downcast::<LightweightTaskFailureSignal>() {
            Ok(signal) => Err(signal.0),
            Err(payload) => panic::resume_unwind(payload),
        },
    }
}

fn run_blocking_io_with_deadline_on_pool<T, F>(
    operation: F,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
    pool: &Arc<BlockingIoPool>,
) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    check_deadline_and_cancellation(deadline, cancellation)?;

    let completion = ChannelValue::host_completion();
    let result = Arc::new(Mutex::new(None::<io::Result<T>>));
    let result_slot = result.clone();
    let completion_signal = completion.clone();
    preserve_blocking_io_submission_error(pool.submit(
        Box::new(move || {
            let outcome = run_blocking_io_job(operation);
            *lock_mutex(&result_slot) = Some(outcome);
            let _ = completion_signal.send(Value::Unit);
            completion_signal.close();
        }),
        deadline,
        cancellation,
    ))?;

    if let Some(outcome) = poll_blocking_io_result(&result, deadline, cancellation) {
        return outcome;
    }

    match completion.recv_result_with_deadline(deadline, cancellation) {
        RecvValueResult::Value(_) => lock_mutex(&result).take().unwrap_or_else(|| {
            Err(io::Error::other(
                "blocking I/O task completed without returning a result",
            ))
        }),
        RecvValueResult::TimedOut => Err(timeout_resource_error()),
        RecvValueResult::Cancelled => Err(cancelled_resource_error()),
        RecvValueResult::Closed => lock_mutex(&result).take().unwrap_or_else(|| {
            Err(io::Error::other(
                "blocking I/O wait ended before the task completed",
            ))
        }),
    }
}

/// Installed by the first generated call that establishes a recovery boundary.
/// Programs without one can discard the native trap-to-result implementation.
pub(crate) static DIRECT_RECOVERY_EXIT: OnceLock<fn()> = OnceLock::new();

fn yield_current_lightweight_task(wait: TaskYield) -> Option<RuntimeSchedulerWakeReason> {
    // An exit inside a call that `control.recover` runs in generated code
    // stops at that call. This returns only when the exit goes further.
    if matches!(wait, TaskYield::Exit) {
        if let Some(stop) = DIRECT_RECOVERY_EXIT.get() {
            stop();
        }
    }
    // A wait inside a generator body goes to the context that resumed it.
    let wait = match generator::generator_wait(wait) {
        Ok(reason) => return reason,
        Err(wait) => wait,
    };
    // Do not keep the task context's Rc alive on the coroutine stack across a
    // suspension. A generated task may be force-reset at that point, and any
    // stack-owned Rc would be deliberately abandoned with its generated
    // frames.
    let yielder_ptr = with_current_lightweight_task_context(|context| context.yielder.get())?;
    if yielder_ptr.is_null() {
        None
    } else {
        let yielder = unsafe { &*yielder_ptr };
        Some(yielder.suspend(wait))
    }
}

fn yield_current_lightweight_wait(
    wait: TaskWaitRegistration,
) -> Option<RuntimeSchedulerWakeReason> {
    yield_current_lightweight_task(TaskYield::Wait(wait))
}

fn yield_now_current_lightweight_task() -> Option<RuntimeSchedulerWakeReason> {
    yield_current_lightweight_task(TaskYield::YieldNow)
}

/// Receives a worker thread makes from queues that still hold values
/// before it yields to other tasks.
const RECEIVE_YIELD_BUDGET: u32 = 32;

thread_local! {
    static RECEIVES_SINCE_YIELD: Cell<u32> = const { Cell::new(0) };
}

/// Yields after a receive from `channel` that left values behind, so
/// tasks receiving from one queue take its values in turn. Once one task
/// has made the last `RECEIVE_YIELD_BUDGET` receives from the queue alone,
/// it yields after every `RECEIVE_YIELD_BUDGET`-th receive instead: a
/// queue's only receiver drains it without a task switch per value, and
/// still lets its producers and other tasks run.
fn yield_after_receive(channel: &ChannelValue) {
    if receive_yield_is_due(channel) {
        let _ = yield_now_current_lightweight_task();
    }
}

/// Notes a receive that left values behind, and returns whether the task
/// yields now (see [`yield_after_receive`]).
fn receive_yield_is_due(channel: &ChannelValue) -> bool {
    if channel.note_receiver() < RECEIVE_YIELD_BUDGET {
        return true;
    }
    RECEIVES_SINCE_YIELD.with(|count| {
        let next = count.get() + 1;
        count.set(if next >= RECEIVE_YIELD_BUDGET {
            0
        } else {
            next
        });
        next >= RECEIVE_YIELD_BUDGET
    })
}

pub fn yield_now_with_runtime_scheduler() {
    let _ = yield_now_current_lightweight_task();
}

/// The result a task recorded just before it handed the scheduler its
/// exit, taken where `control.recover` stops the exit (ADR-0104).
pub struct PendingTaskExit(TaskExecutionResult);

impl PendingTaskExit {
    /// Takes the exit the running task just recorded, if it recorded one.
    pub fn take() -> Option<Self> {
        CURRENT_LIGHTWEIGHT_TASK_EXIT
            .with(|slot| slot.borrow_mut().take())
            .map(Self)
    }

    /// Records a trap diagnostic as a pending task exit.
    pub fn from_trap(diagnostic: Diagnostic) -> Self {
        Self(TaskExecutionResult::Ready(Err(diagnostic)))
    }

    /// Whether the pending task exit represents task cancellation.
    pub fn is_cancelled(&self) -> bool {
        matches!(self.0, TaskExecutionResult::Cancelled)
    }

    /// The trap, when the task was exiting because it failed. Any other
    /// exit, such as cancellation, comes back unchanged.
    pub fn into_trap(self) -> std::result::Result<Diagnostic, Self> {
        match self.0 {
            TaskExecutionResult::Ready(Err(trap)) => Ok(trap),
            other => Err(Self(other)),
        }
    }

    /// Records the exit again, for the code that is about to hand it on.
    pub fn restore(self) {
        CURRENT_LIGHTWEIGHT_TASK_EXIT.with(|slot| *slot.borrow_mut() = Some(self.0));
    }

    /// Lets the exit go on to the enclosing context.
    pub fn resume(self) -> ! {
        exit_current_lightweight_task(self.0)
    }
}

fn exit_current_lightweight_task(result: TaskExecutionResult) -> ! {
    CURRENT_LIGHTWEIGHT_TASK_EXIT.with(|slot| *slot.borrow_mut() = Some(result));
    let _ = yield_current_lightweight_task(TaskYield::Exit);
    std::process::abort()
}

pub fn fail_current_lightweight_task(diagnostic: Diagnostic) -> ! {
    exit_current_lightweight_task(TaskExecutionResult::Ready(Err(diagnostic)))
}

pub fn cancel_current_lightweight_task_boundary() -> ! {
    exit_current_lightweight_task(TaskExecutionResult::Cancelled)
}

impl TaskWaitRegistration {
    fn reachability_snapshot(&self) -> TaskWaitReachability {
        TaskWaitReachability {
            recv_channels: self
                .recv_channels
                .iter()
                .map(|channel| Arc::downgrade(&channel.inner))
                .collect(),
            ignore_closed_recv_channels: self.ignore_closed_recv_channels,
            send_channels: self
                .send_channels
                .iter()
                .map(|channel| Arc::downgrade(&channel.inner))
                .collect(),
            task_waits: self
                .task_waits
                .iter()
                .map(|task| Arc::downgrade(&task.inner))
                .collect(),
            deadline: self.deadline,
            cancellation: self.cancellation.clone(),
        }
    }

    fn ready_reason(&self, fd_ready: bool) -> Option<RuntimeSchedulerWakeReason> {
        if self
            .cancellation
            .as_ref()
            .is_some_and(CancellationContext::is_cancelled)
        {
            return Some(RuntimeSchedulerWakeReason::Cancelled);
        }
        // A wait on a descriptor alone, the usual one, names no channel
        // and no task.
        let has_sources = !(self.recv_channels.is_empty()
            && self.send_channels.is_empty()
            && self.task_waits.is_empty());
        if has_sources && self.source_is_ready() {
            return Some(RuntimeSchedulerWakeReason::Ready);
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Some(RuntimeSchedulerWakeReason::TimedOut);
        }
        if fd_ready {
            return Some(RuntimeSchedulerWakeReason::Ready);
        }
        None
    }

    /// Whether a channel or a task this wait names is ready.
    #[inline(never)]
    fn source_is_ready(&self) -> bool {
        self.recv_channels
            .iter()
            .any(|channel| channel.is_ready_for_scheduler_recv(self.ignore_closed_recv_channels))
            || self
                .send_channels
                .iter()
                .any(ChannelValue::is_ready_for_scheduler_send)
            || self.task_waits.iter().any(TaskValue::is_completed)
    }

    fn subscribe_reactor(&self, subscription: &ReactorSubscription) {
        for channel in &self.recv_channels {
            channel.subscribe_reactor_recv(subscription, self.ignore_closed_recv_channels);
        }
        for channel in &self.send_channels {
            channel.subscribe_reactor_send(subscription);
        }
        for task in &self.task_waits {
            task.subscribe_reactor_completion(subscription);
        }
        if let Some(cancellation) = &self.cancellation {
            cancellation.subscribe_reactor(subscription);
        }
        #[cfg(test)]
        bind_task_wait_ready_enqueue_counter(subscription.identity());
        #[cfg(test)]
        AFTER_TASK_WAIT_SUBSCRIBE_HOOK.with(|slot| {
            if let Some(hook) = slot.borrow_mut().take() {
                hook();
            }
        });
    }

    fn unsubscribe_reactor(&self, subscription: &ReactorSubscription) {
        for channel in &self.recv_channels {
            channel.unsubscribe_reactor_recv(subscription);
        }
        for channel in &self.send_channels {
            channel.unsubscribe_reactor_send(subscription);
        }
        for task in &self.task_waits {
            task.unsubscribe_reactor_completion(subscription);
        }
        if let Some(cancellation) = &self.cancellation {
            cancellation.unsubscribe_reactor(subscription);
        }
    }
}

fn new_lightweight_task_state(result_is_repeatable: bool) -> Arc<TaskState> {
    Arc::new(TaskState {
        handle: Mutex::new(TaskHandle::Running),
        completed: AtomicBool::new(false),
        lightweight: true,
        result_is_repeatable,
        result_observation_claimed: AtomicBool::new(false),
        waits_without_deadline: AtomicBool::new(false),
        current_wait: Mutex::new(None),
        join_dependencies: Mutex::new(None),
        observed_failure: AtomicBool::new(false),
        completion_reactor_subscribers: Mutex::new(IdHashMap::default()),
        group_failure_wake_flags: Mutex::new(GroupWakeFlags::default()),
        group_completion_wake_flags: Mutex::new(GroupWakeFlags::default()),
        runtime_type_name: HeldTypeName::default(),
    })
}

fn complete_lightweight_task_state(task_state: &Arc<TaskState>, result: TaskExecutionResult) {
    let failed = matches!(result, TaskExecutionResult::Ready(Err(_)));
    task_state
        .waits_without_deadline
        .store(false, Ordering::SeqCst);
    *lock_mutex(&task_state.current_wait) = None;
    *lock_mutex(&task_state.join_dependencies) = None;
    {
        let mut state = lock_mutex(&task_state.handle);
        *state = TaskHandle::Completed(result);
        task_state.completed.store(true, Ordering::SeqCst);
    }
    wake_reactor_subscribers(&task_state.completion_reactor_subscribers);
    if failed {
        notify_group_failure_wake_flags(task_state);
    }
    notify_group_completion_wake_flags(task_state);
    notify_runtime_scheduler_if_started();
}

fn cancel_unadmitted_lightweight_task(request: PreparedLightweightTask) -> Option<Diagnostic> {
    let PreparedLightweightTask {
        spawned_at: _,
        state,
        stack,
        cancellation,
        entry,
        forced_exit_cleanup,
    } = request;
    drop(entry);
    drop(cancellation);
    recycle_task_stack(stack);
    let cleanup_panic = forced_exit_cleanup.and_then(|cleanup| {
        panic::catch_unwind(AssertUnwindSafe(cleanup))
            .err()
            .map(|payload| {
                Diagnostic::new(format!(
                    "internal error: Aura task cleanup panicked: {}",
                    task_panic_message(&*payload)
                ))
            })
    });
    complete_lightweight_task_state(&state, TaskExecutionResult::Cancelled);
    cleanup_panic
}

fn prepare_lightweight_task(
    cancellation: Option<CancellationContext>,
    stack_size: Option<usize>,
    result_is_repeatable: bool,
    entry: LightweightTaskEntry,
    forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
) -> std::result::Result<(TaskValue, PreparedLightweightTask), Diagnostic> {
    let stack = take_pooled_task_stack(stack_size.unwrap_or(LIGHTWEIGHT_TASK_STACK_SIZE))?;
    let state = new_lightweight_task_state(result_is_repeatable);
    let task = TaskValue {
        inner: state.clone(),
    };
    Ok((
        task,
        PreparedLightweightTask {
            spawned_at: Instant::now(),
            state,
            stack,
            cancellation,
            entry,
            forced_exit_cleanup,
        },
    ))
}

/// The most task workers `AURA_WORKERS` may ask for. Each worker is an OS
/// thread with its own queues, so a count past this is refused before any
/// is made.
pub const MAX_LIGHTWEIGHT_WORKERS: usize = 4096;

pub fn decode_lightweight_worker_count(
    override_value: Option<&OsStr>,
    available_workers: usize,
) -> std::result::Result<usize, Diagnostic> {
    let Some(raw) = override_value else {
        return if available_workers > 0 {
            Ok(available_workers)
        } else {
            Err(Diagnostic::coded(
                "AU4006",
                "Aura runtime detected zero available workers",
            ))
        };
    };
    let rendered = raw.to_string_lossy();
    let valid_digits = !rendered.is_empty() && rendered.bytes().all(|byte| byte.is_ascii_digit());
    if valid_digits {
        if let Ok(workers) = rendered.parse::<usize>() {
            if workers > MAX_LIGHTWEIGHT_WORKERS {
                return Err(Diagnostic::coded(
                    "AU4006",
                    format!(
                        "invalid AURA_WORKERS value `{rendered}`: expected at most {MAX_LIGHTWEIGHT_WORKERS} workers"
                    ),
                ));
            }
            if workers > 0 {
                return Ok(workers);
            }
        }
    }
    Err(Diagnostic::coded(
        "AU4006",
        format!("invalid AURA_WORKERS value `{rendered}`: expected a positive integer"),
    ))
}

fn lightweight_worker_count() -> std::result::Result<usize, Diagnostic> {
    let available = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    decode_lightweight_worker_count(std::env::var_os("AURA_WORKERS").as_deref(), available)
}

#[derive(Clone, Copy, Default)]
struct LightweightWorkerFaults {
    #[cfg(test)]
    reactor_initialization_at: Option<usize>,
    #[cfg(test)]
    worker_panic_at: Option<usize>,
    #[cfg(test)]
    thread_spawn_at: Option<usize>,
}

impl LightweightWorkerFaults {
    fn reactor_initialization_error(self, worker_index: usize) -> Option<io::Error> {
        #[cfg(test)]
        if self.reactor_initialization_at == Some(worker_index) {
            return Some(io::Error::other(
                "injected Aura worker reactor initialization failure",
            ));
        }
        let _ = worker_index;
        None
    }

    fn should_panic_worker(self, worker_index: usize) -> bool {
        #[cfg(test)]
        if self.worker_panic_at == Some(worker_index) {
            return true;
        }
        let _ = worker_index;
        false
    }

    fn thread_spawn_error(self, worker_index: usize) -> Option<io::Error> {
        #[cfg(test)]
        if self.thread_spawn_at == Some(worker_index) {
            return Some(io::Error::other(
                "injected Aura worker thread spawn failure",
            ));
        }
        let _ = worker_index;
        None
    }
}

impl LightweightWorkerCoordinator {
    fn new(worker_count: usize) -> Arc<Self> {
        Arc::new(Self {
            inboxes: (0..worker_count)
                .map(|_| LightweightWorkerInbox {
                    dispatches: task_preemption::DispatchQueue::default(),
                    requests: Mutex::new(VecDeque::new()),
                    queued: AtomicUsize::new(0),
                    newest: Mutex::new(None),
                    has_newest: AtomicBool::new(false),
                    started: AtomicBool::new(false),
                    parked: AtomicBool::new(false),
                    reactor: Mutex::new(None),
                    cleanup_complete: AtomicBool::new(false),
                })
                .collect(),
            next_worker: AtomicUsize::new(0),
            next_task_id: AtomicU64::new(1),
            pending_requests: AtomicUsize::new(0),
            parked_workers: AtomicUsize::new(0),
            searching: AtomicUsize::new(0),
            shutdown: AtomicBool::new(false),
            cleanup_workers: AtomicUsize::new(0),
            fatal: Mutex::new(None),
            started_tasks: AtomicUsize::new(0),
            serves_library: false,
        })
    }

    fn submit(&self, request: PreparedLightweightTask) {
        self.started_tasks.fetch_add(1, Ordering::SeqCst);
        let worker_index = self.next_worker.fetch_add(1, Ordering::SeqCst) % self.inboxes.len();
        self.push_request(worker_index, request);
        self.notify_worker(worker_index);
    }

    fn push_request(&self, worker_index: usize, request: PreparedLightweightTask) {
        self.pending_requests.fetch_add(1, Ordering::SeqCst);
        let inbox = &self.inboxes[worker_index];
        let mut requests = lock_mutex(&inbox.requests);
        requests.push_back(request);
        inbox.queued.store(requests.len(), Ordering::SeqCst);
    }

    fn notify_worker(&self, worker_index: usize) {
        let reactor = lock_mutex(&self.inboxes[worker_index].reactor).clone();
        if let Some(reactor) = reactor {
            if let Err(error) = reactor.notify_control() {
                self.fail(Diagnostic::coded(
                    "AU4005",
                    format!("failed to wake Aura worker {worker_index}: {error}"),
                ));
            }
        }
    }

    fn wake_parked_worker(&self, from_worker: usize) {
        if self.parked_workers.load(Ordering::SeqCst) == 0 {
            return;
        }
        let count = self.inboxes.len();
        for offset in 1..=count {
            let worker_index = (from_worker + offset) % count;
            if self.unpark(worker_index) {
                self.notify_worker(worker_index);
                return;
            }
        }
    }

    /// Marks `worker_index` parked. The caller checks for work again
    /// afterwards, so a push either sees the flag or is seen by that check.
    fn park(&self, worker_index: usize) {
        if !self.inboxes[worker_index]
            .parked
            .swap(true, Ordering::SeqCst)
        {
            self.parked_workers.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Clears `worker_index`'s parked flag; returns whether it was set.
    fn unpark(&self, worker_index: usize) -> bool {
        if self.inboxes[worker_index]
            .parked
            .swap(false, Ordering::SeqCst)
        {
            self.parked_workers.fetch_sub(1, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    /// Makes `request` the newest child of `worker_index`, moving the
    /// previous newest child to the stealable inbox.
    fn place_newest(&self, worker_index: usize, request: PreparedLightweightTask) {
        let inbox = &self.inboxes[worker_index];
        self.pending_requests.fetch_add(1, Ordering::SeqCst);
        let older = {
            let mut newest = lock_mutex(&inbox.newest);
            let older = newest.replace((request, Instant::now()));
            inbox.has_newest.store(true, Ordering::SeqCst);
            older
        };
        if let Some((older, _)) = older {
            // `older` stays counted as pending; it only changes place.
            let mut requests = lock_mutex(&inbox.requests);
            requests.push_back(older);
            inbox.queued.store(requests.len(), Ordering::SeqCst);
        }
        // A parked worker takes the newest child only if this worker does
        // not come back for it soon, as when its task blocks the thread.
        if self.searching.load(Ordering::SeqCst) == 0 {
            self.wake_parked_worker(worker_index);
        }
    }

    /// Takes `worker_index`'s newest child. A thief passes `min_age`, and
    /// takes the child only once it has waited at least that long.
    fn take_newest(
        &self,
        worker_index: usize,
        min_age: Option<StdDuration>,
    ) -> Option<PreparedLightweightTask> {
        let inbox = &self.inboxes[worker_index];
        if !inbox.has_newest.load(Ordering::SeqCst) {
            return None;
        }
        let mut newest = lock_mutex(&inbox.newest);
        if let (Some(min_age), Some((_, arrived))) = (min_age, newest.as_ref()) {
            if arrived.elapsed() < min_age {
                return None;
            }
        }
        let (request, _) = newest.take()?;
        inbox.has_newest.store(false, Ordering::SeqCst);
        drop(newest);
        self.pending_requests.fetch_sub(1, Ordering::SeqCst);
        Some(request)
    }

    /// Takes the oldest queued child of `worker_index` if it has waited at
    /// least `age` since it was started.
    fn take_request_older_than(
        &self,
        worker_index: usize,
        age: StdDuration,
    ) -> Option<PreparedLightweightTask> {
        let inbox = &self.inboxes[worker_index];
        if inbox.queued.load(Ordering::SeqCst) == 0 {
            return None;
        }
        let mut requests = lock_mutex(&inbox.requests);
        if requests.front()?.spawned_at.elapsed() < age {
            return None;
        }
        let request = requests.pop_front()?;
        inbox.queued.store(requests.len(), Ordering::SeqCst);
        drop(requests);
        self.pending_requests.fetch_sub(1, Ordering::SeqCst);
        Some(request)
    }

    /// Whether no worker is parked or looking for work to steal.
    fn all_workers_busy(&self) -> bool {
        self.parked_workers.load(Ordering::SeqCst) == 0
            && self.searching.load(Ordering::SeqCst) == 0
    }

    /// Whether another inbox has a pending dispatch or a child that has
    /// waited long enough for this worker to steal.
    #[cfg(test)]
    fn has_stealable_work(&self, worker_index: usize) -> bool {
        self.stealable_in(worker_index) == Some(StdDuration::ZERO)
    }

    /// How long until this worker may take a dispatch or a child from
    /// another inbox, zero when it may now. `None` when there is neither.
    ///
    /// This reads memory the other workers write for every child, so a
    /// worker that looks often slows the workers that have work.
    fn stealable_in(&self, worker_index: usize) -> Option<StdDuration> {
        let mut soonest: Option<StdDuration> = None;
        for (index, inbox) in self.inboxes.iter().enumerate() {
            if index == worker_index || !inbox.started.load(Ordering::SeqCst) {
                continue;
            }
            if inbox.dispatches.has_work() {
                return Some(StdDuration::ZERO);
            }
            let newest = inbox.has_newest.load(Ordering::SeqCst).then(|| {
                let newest = lock_mutex(&inbox.newest);
                let (_, arrived) = newest.as_ref()?;
                Some(NEWEST_CHILD_STEAL_AGE.saturating_sub(arrived.elapsed()))
            });
            let queued = (inbox.queued.load(Ordering::SeqCst) > 0).then(|| {
                let requests = lock_mutex(&inbox.requests);
                let oldest = requests.front()?;
                Some(QUEUED_CHILD_STEAL_AGE.saturating_sub(oldest.spawned_at.elapsed()))
            });
            soonest = [soonest, newest.flatten(), queued.flatten()]
                .into_iter()
                .flatten()
                .min();
            if soonest == Some(StdDuration::ZERO) {
                break;
            }
        }
        soonest
    }

    /// Spins in `reactor` until a notification arrives, this worker may
    /// steal something, or [`WORKER_IDLE_SPIN`] is over. No child may be
    /// taken before it has waited [`NEWEST_CHILD_STEAL_AGE`], so between two
    /// looks that far apart nothing is missed.
    fn spin_for_stealable_work(&self, worker_index: usize, reactor: &RuntimeReactor) {
        let mut next_look = Instant::now();
        reactor.spin_for_notification_or(WORKER_IDLE_SPIN, || {
            let now = Instant::now();
            if now < next_look {
                return false;
            }
            let wait = self
                .stealable_in(worker_index)
                .map_or(NEWEST_CHILD_STEAL_AGE, |wait| {
                    wait.min(NEWEST_CHILD_STEAL_AGE)
                });
            next_look = now + wait;
            wait.is_zero()
        });
    }

    /// Ends this worker's search. The last searcher wakes a parked worker
    /// when more children wait, also ones too young to steal yet: a child
    /// pushed while a worker searched woke no one.
    fn stop_searching(&self, worker_index: usize) {
        if self.searching.fetch_sub(1, Ordering::SeqCst) == 1
            && self.has_waiting_children(worker_index)
        {
            self.wake_parked_worker(worker_index);
        }
    }

    /// Whether `worker_index` holds a child that has not run.
    fn has_own_children(&self, worker_index: usize) -> bool {
        let inbox = &self.inboxes[worker_index];
        inbox.has_newest.load(Ordering::SeqCst) || inbox.queued.load(Ordering::SeqCst) > 0
    }

    /// Whether another worker holds a child that may become stealable
    /// once it has waited long enough.
    fn has_waiting_children(&self, worker_index: usize) -> bool {
        self.inboxes.iter().enumerate().any(|(index, inbox)| {
            index != worker_index
                && inbox.started.load(Ordering::SeqCst)
                && self.has_own_children(index)
        })
    }

    /// Takes half, rounded up, of the first other inbox that holds tasks
    /// that have not run. The thief admits one and shares the rest.
    fn steal(&self, thief: usize) -> Vec<PreparedLightweightTask> {
        let count = self.inboxes.len();
        for offset in 1..count {
            let victim = &self.inboxes[(thief + offset) % count];
            if !victim.started.load(Ordering::SeqCst) || victim.queued.load(Ordering::SeqCst) == 0 {
                continue;
            }
            let mut requests = lock_mutex(&victim.requests);
            if requests
                .front()
                .is_none_or(|oldest| oldest.spawned_at.elapsed() < QUEUED_CHILD_STEAL_AGE)
            {
                continue;
            }
            let take = requests.len().div_ceil(2);
            let stolen: Vec<_> = requests.drain(..take).collect();
            victim.queued.store(requests.len(), Ordering::SeqCst);
            drop(requests);
            self.pending_requests
                .fetch_sub(stolen.len(), Ordering::SeqCst);
            return stolen;
        }
        for offset in 1..count {
            let victim = (thief + offset) % count;
            if let Some(request) = self.take_newest(victim, Some(NEWEST_CHILD_STEAL_AGE)) {
                return vec![request];
            }
        }
        Vec::new()
    }

    fn register_reactor(&self, worker_index: usize, reactor: ReactorHandle) {
        *lock_mutex(&self.inboxes[worker_index].reactor) = Some(reactor.clone());
        self.inboxes[worker_index]
            .started
            .store(true, Ordering::SeqCst);
        if self.shutdown.load(Ordering::SeqCst) {
            let _ = reactor.notify_control();
        }
    }

    fn take_request(&self, worker_index: usize) -> Option<PreparedLightweightTask> {
        let inbox = &self.inboxes[worker_index];
        if inbox.queued.load(Ordering::SeqCst) == 0 {
            return self.take_newest(worker_index, None);
        }
        let mut requests = lock_mutex(&inbox.requests);
        let request = requests.pop_front()?;
        inbox.queued.store(requests.len(), Ordering::SeqCst);
        drop(requests);
        self.pending_requests.fetch_sub(1, Ordering::SeqCst);
        Some(request)
    }

    fn next_task_id(&self) -> u64 {
        self.next_task_id.fetch_add(1, Ordering::SeqCst)
    }

    fn fail(&self, diagnostic: Diagnostic) {
        let mut fatal = lock_mutex(&self.fatal);
        if fatal.is_none() {
            *fatal = Some(diagnostic);
        }
        drop(fatal);
        self.begin_shutdown();
    }

    fn begin_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.notify_all_workers();
    }

    fn notify_all_workers(&self) {
        for inbox in &self.inboxes {
            if let Some(reactor) = lock_mutex(&inbox.reactor).as_ref() {
                let _ = reactor.notify_control();
            }
        }
    }

    fn fatal_diagnostic(&self) -> Option<Diagnostic> {
        lock_mutex(&self.fatal).clone()
    }

    fn mark_cleanup_complete(&self, worker_index: usize) {
        if self.inboxes[worker_index]
            .cleanup_complete
            .swap(true, Ordering::SeqCst)
        {
            return;
        }
        self.cleanup_workers.fetch_add(1, Ordering::SeqCst);
        self.notify_all_workers();
    }

    fn cleanup_is_globally_complete(&self) -> bool {
        self.cleanup_workers.load(Ordering::SeqCst) == self.inboxes.len()
            && self.pending_requests.load(Ordering::SeqCst) == 0
    }
}

impl LightweightTaskSpawnTarget {
    fn submit(&self, owner: usize, request: PreparedLightweightTask) {
        match self {
            Self::Local(requests) => requests.borrow_mut().push_back(request),
            Self::Worker {
                workers,
                worker_index,
            } if *worker_index == owner => workers.place_newest(owner, request),
            Self::Worker { workers, .. } => {
                // The parent runs on another carrier. Its owner may have
                // parked since issuing the dispatch, so wake it directly.
                workers.push_request(owner, request);
                workers.notify_worker(owner);
            }
        }
    }
}

impl LightweightTaskScheduler {
    #[cfg(test)]
    fn new() -> Self {
        Self {
            next_task_id: 1,
            next_wait_epoch: 1,
            spawn_requests: Rc::new(RefCell::new(VecDeque::new())),
            ready: VecDeque::new(),
            advanced_grant: false,
            waiting: IdHashMap::default(),
            tasks: IdHashMap::default(),
            reactor: RuntimeReactor::new()
                .expect("the Aura lightweight-task reactor must initialize"),
            reactor_failure: None,
            ready_turns_since_local_reactor_poll: 0,
            ready_turns_since_io_reactor_poll: 0,
            ready_turns_since_inbox_admission: 0,
            last_starvation_admission: None,
            worker_index: 0,
            workers: None,
        }
    }

    fn new_for_worker(
        worker_index: usize,
        workers: Arc<LightweightWorkerCoordinator>,
        faults: LightweightWorkerFaults,
    ) -> std::result::Result<Self, Diagnostic> {
        let reactor = faults
            .reactor_initialization_error(worker_index)
            .map_or_else(RuntimeReactor::new, Err)
            .map_err(|error| {
                Diagnostic::coded(
                    "AU4005",
                    format!("failed to initialize Aura worker {worker_index} reactor: {error}"),
                )
            })?;
        workers.register_reactor(worker_index, reactor.handle());
        Ok(Self {
            next_task_id: 1,
            next_wait_epoch: 1,
            spawn_requests: Rc::new(RefCell::new(VecDeque::new())),
            ready: VecDeque::new(),
            advanced_grant: false,
            waiting: IdHashMap::default(),
            tasks: IdHashMap::default(),
            reactor,
            reactor_failure: None,
            ready_turns_since_local_reactor_poll: 0,
            ready_turns_since_io_reactor_poll: 0,
            ready_turns_since_inbox_admission: 0,
            last_starvation_admission: None,
            worker_index,
            workers: Some(workers),
        })
    }

    #[cfg(test)]
    fn spawn_task<F>(
        &mut self,
        cancellation: Option<CancellationContext>,
        entry: F,
    ) -> std::result::Result<TaskValue, Diagnostic>
    where
        F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    {
        self.spawn_task_with_stack(cancellation, None, entry)
    }

    #[cfg(test)]
    fn spawn_task_with_stack<F>(
        &mut self,
        cancellation: Option<CancellationContext>,
        stack_size: Option<usize>,
        entry: F,
    ) -> std::result::Result<TaskValue, Diagnostic>
    where
        F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    {
        self.spawn_task_with_forced_exit_cleanup(cancellation, stack_size, entry, None)
    }

    #[cfg(test)]
    fn spawn_task_with_forced_exit_cleanup<F>(
        &mut self,
        cancellation: Option<CancellationContext>,
        stack_size: Option<usize>,
        entry: F,
        forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
    ) -> std::result::Result<TaskValue, Diagnostic>
    where
        F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    {
        let (task, request) = prepare_lightweight_task(
            cancellation,
            stack_size,
            true,
            Box::new(entry),
            forced_exit_cleanup,
        )?;
        self.admit_spawn_request(request);
        Ok(task)
    }

    fn admit_spawn_request(&mut self, mut request: PreparedLightweightTask) {
        let task_id = if let Some(workers) = &self.workers {
            workers.next_task_id()
        } else {
            let task_id = self.next_task_id;
            self.next_task_id += 1;
            task_id
        };
        let spawn_target = match &self.workers {
            Some(workers) if workers.inboxes.len() > 1 => LightweightTaskSpawnTarget::Worker {
                workers: workers.clone(),
                worker_index: self.worker_index,
            },
            // One worker has no one to share with, so its children keep the
            // FIFO admission order through the scheduler-local queue.
            _ => LightweightTaskSpawnTarget::Local(self.spawn_requests.clone()),
        };

        let context = Rc::new(LightweightTaskContext {
            foreign_borrow: Cell::new(None),
            spawn_target,
            task_id,
            worker_index: Cell::new(self.worker_index),
            yielder: Cell::new(std::ptr::null()),
            cancellation: request.cancellation,
            task_state: Arc::downgrade(&request.state),
            registered_queue_roles: RefCell::new(Vec::new()),
            sync_holder: sync_host::HolderState::default(),
            workers: self.workers.clone(),
        });
        let stack_bounds = task_stack_bounds(&request.stack.stack);
        let stack_size = request.stack.size;
        let stack_home = request.stack.home.take();
        let coroutine = Coroutine::with_stack(request.stack.stack, move |yielder, _| {
            let context_was_installed = with_current_lightweight_task_context(|context| {
                context.yielder.set(yielder as *const _);
            })
            .is_some();
            debug_assert!(
                context_was_installed,
                "a lightweight coroutine must resume inside its owned task context"
            );
            finalize_task_execution(request.entry)
        });

        self.tasks.insert(
            task_id,
            LightweightTaskRecord {
                remaining: task_preemption::SLICE,
                preempted: false,
                state: request.state,
                context,
                coroutine,
                forced_exit_cleanup: request.forced_exit_cleanup,
                stack_bounds,
                stack_size,
                stack_home,
            },
        );
        self.ready
            .push_back((task_id, RuntimeSchedulerWakeReason::Ready));
    }

    fn drain_spawn_requests(&mut self) {
        loop {
            let request = self.spawn_requests.borrow_mut().pop_front();
            let Some(request) = request else {
                break;
            };
            self.admit_spawn_request(request);
        }
        let newest = self
            .workers
            .as_ref()
            .and_then(|workers| workers.take_newest(self.worker_index, None));
        if let Some(request) = newest {
            self.admit_spawn_request(request);
        }
    }

    /// Whether children of this worker's tasks may run on other workers.
    fn shares_work(&self) -> bool {
        self.workers
            .as_ref()
            .is_some_and(|workers| workers.inboxes.len() > 1)
    }

    /// Admits one task from this worker's own inbox, if it holds one.
    fn admit_one_worker_request(&mut self) -> bool {
        let Some(workers) = self.workers.clone() else {
            return false;
        };
        match workers.take_request(self.worker_index) {
            Some(request) => {
                self.admit_spawn_request(request);
                true
            }
            None => false,
        }
    }

    /// Prefer work this carrier can execute itself. Otherwise steal
    /// scheduling responsibility for a preempted task.
    fn steal_worker_requests(&mut self) -> bool {
        self.steal_unstarted()
            || self
                .workers
                .as_ref()
                .is_some_and(|workers| workers.steal_dispatch(self.worker_index))
    }

    fn steal_unstarted(&mut self) -> bool {
        // A request is counted before it enters an inbox and after it
        // leaves one, so no count means no inbox holds one.
        let Some(workers) = self
            .workers
            .as_ref()
            .filter(|workers| workers.pending_requests.load(Ordering::SeqCst) != 0)
            .cloned()
        else {
            return false;
        };
        let mut stolen = workers.steal(self.worker_index).into_iter();
        let Some(first) = stolen.next() else {
            return false;
        };
        // Run one now. The rest wait in this worker's own stealable inbox,
        // so a third worker can still take them before they need a carrier.
        for request in stolen {
            workers.push_request(self.worker_index, request);
        }
        self.admit_spawn_request(first);
        true
    }

    fn drain_worker_requests(&mut self, admit: bool) {
        let Some(workers) = self.workers.clone() else {
            return;
        };
        while let Some(request) = workers.take_request(self.worker_index) {
            if admit {
                self.admit_spawn_request(request);
            } else {
                if let Some(diagnostic) = cancel_unadmitted_lightweight_task(request) {
                    workers.fail(diagnostic);
                }
            }
        }
    }

    fn complete_task(
        &mut self,
        task_id: u64,
        task_state: &Arc<TaskState>,
        result: TaskExecutionResult,
    ) {
        self.disarm_wait(task_id);
        complete_lightweight_task_state(task_state, result);
    }

    fn resume_task(&mut self, task_id: u64, reason: RuntimeSchedulerWakeReason) {
        // The record stays in the table while its task runs, and leaves it
        // only when the task ends. Nothing the turn does reads it there: the
        // coroutine never reaches the scheduler, retiring the wait only
        // clears what the lines below clear, and the admissions after the
        // turn insert other tasks.
        // A task the reactor woke has left the wait table already, so the
        // record is looked up once.
        if self.waiting.contains_key(&task_id) && self.tasks.contains_key(&task_id) {
            self.disarm_wait(task_id);
        }
        let Some(record) = self.tasks.get_mut(&task_id) else {
            return;
        };
        record
            .state
            .waits_without_deadline
            .store(false, Ordering::SeqCst);
        *lock_mutex(&record.state.current_wait) = None;
        let _guard = enter_lightweight_task_context(&record.context);
        let _stack_guard = enter_task_stack_bounds(record.stack_bounds);
        if record.preempted {
            let workers = self
                .workers
                .as_ref()
                .expect("only worker pools offer dispatches");
            let owner = workers.inboxes[self.worker_index]
                .dispatches
                .dispatch(task_id, self.worker_index);
            record.context.worker_index.set(owner);
            record.preempted = false;
        }
        let start = Instant::now();
        let outcome = record.coroutine.resume(reason);
        // MIR and native loops, recursive entries and explicit yields
        // all arrive here. An early yield gives local peers a turn but
        // does not renew the budget, even on an immediate redispatch.
        if matches!(outcome, CoroutineResult::Yield(TaskYield::YieldNow)) {
            record.remaining = record.remaining.saturating_sub(start.elapsed());
        } else {
            record.remaining = task_preemption::SLICE;
        }
        let expired = record.remaining.is_zero();
        if expired {
            record.remaining = task_preemption::SLICE;
            record.preempted = self
                .workers
                .as_ref()
                .is_some_and(|workers| workers.inboxes.len() > 1);
        }
        // A running coroutine may prepare children, but it never aliases the
        // scheduler itself. Admit those owned requests before deciding what
        // happens to the parent so a child can be waited immediately and FIFO
        // order remains child-before-parent on a yielding turn.
        self.drain_spawn_requests();
        if !self.shares_work() {
            self.drain_worker_requests(true);
        }
        match outcome {
            CoroutineResult::Yield(TaskYield::Wait(wait)) => {
                if let Some(reason) = wait.ready_reason(false) {
                    self.ready.push_back((task_id, reason));
                } else {
                    self.arm_wait(task_id, wait);
                }
            }
            CoroutineResult::Yield(TaskYield::YieldNow) => {
                // A single worker already rotates runnable peers and
                // polls on a fixed turn count. An extra poll here would let
                // a just-woken queue waiter cut into that rotation.
                if expired && self.shares_work() {
                    if let Err(error) = self.admit_reactor_events_nonblocking() {
                        self.record_reactor_failure("polling at slice expiry", error);
                    }
                    if !self.admit_one_worker_request() {
                        self.steal_unstarted();
                    }
                    let workers = self.workers.as_ref().unwrap();
                    workers.inboxes[self.worker_index].dispatches.offer(task_id);
                    workers.wake_parked_worker(self.worker_index);
                }
                self.ready
                    .push_back((task_id, RuntimeSchedulerWakeReason::Ready));
            }
            CoroutineResult::Yield(TaskYield::Exit) => {
                let mut record = self.take_ended_task(task_id);
                record.context.yielder.set(std::ptr::null());
                let result = CURRENT_LIGHTWEIGHT_TASK_EXIT
                    .with(|slot| slot.borrow_mut().take())
                    .unwrap_or_else(|| {
                        TaskExecutionResult::Ready(Err(Diagnostic::new(
                            "internal error: lightweight task exited without a result",
                        )))
                    });
                if let Some(cleanup) = record.forced_exit_cleanup.take() {
                    // Direct-backend tasks suspend below generated native frames. Those
                    // frames cannot be crossed by corosensei's forced Rust unwind on all
                    // supported platforms, so their owned state is deliberately externalized
                    // into this scheduler callback before the stack is reset.
                    unsafe {
                        record.coroutine.force_reset();
                    }
                    cleanup();
                } else {
                    // Pure-Rust and MIR tasks can unwind normally, preserving Drop values on
                    // cancellation and failure.
                    record.coroutine.force_unwind();
                }
                // Forced cleanup and Rust destructors run while the task
                // context is still active and may synchronously start owned
                // child work. Admit those requests before retiring the parent.
                self.drain_spawn_requests();
                sync_host::holder_ended(&record.context.sync_holder);
                self.complete_task(task_id, &record.state, result);
                retire_lightweight_task_record(record);
            }
            CoroutineResult::Return(result) => {
                let record = self.take_ended_task(task_id);
                record.context.yielder.set(std::ptr::null());
                sync_host::holder_ended(&record.context.sync_holder);
                self.complete_task(task_id, &record.state, result);
                retire_lightweight_task_record(record);
            }
        }
    }

    /// The record of a task whose turn ended it, out of the table.
    fn take_ended_task(&mut self, task_id: u64) -> LightweightTaskRecord {
        self.tasks
            .remove(&task_id)
            .expect("a task stays in the table until it ends")
    }

    fn arm_wait(&mut self, task_id: u64, registration: TaskWaitRegistration) {
        let key = WaitKey(task_id, self.next_wait_epoch);
        self.next_wait_epoch = self
            .next_wait_epoch
            .checked_add(1)
            .expect("Aura lightweight-task wait epoch exhausted");
        if let Err(error) = self.reactor.begin_wait(key) {
            self.record_reactor_failure("beginning a task wait", error);
            return;
        }

        let subscription = ReactorSubscription::new(key, self.reactor.handle());
        if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(|| {
            registration.subscribe_reactor(&subscription);
        })) {
            registration.unsubscribe_reactor(&subscription);
            let _ = self.reactor.cancel_wait(key);
            panic::resume_unwind(payload);
        }
        if let Some(reason) = registration.ready_reason(false) {
            #[cfg(test)]
            record_task_wait_ready_enqueue(subscription.identity());
            registration.unsubscribe_reactor(&subscription);
            let _ = self.reactor.cancel_wait(key);
            self.ready.push_back((task_id, reason));
            return;
        }

        let armed = registration
            .deadline
            .map(|deadline| self.reactor.add_deadline(key, deadline))
            .transpose()
            .and_then(|_| self.arm_fd_wait(key, registration.fd_wait));
        if let Err(error) = armed {
            registration.unsubscribe_reactor(&subscription);
            let _ = self.reactor.cancel_wait(key);
            self.record_reactor_failure("registering a task wait", error);
            return;
        }

        let waits_without_deadline = registration.deadline.is_none();
        let current_wait = registration.reachability_snapshot();
        self.waiting.insert(
            task_id,
            LightweightTaskWait {
                key,
                registration,
                subscription,
            },
        );
        if let Some(record) = self.tasks.get(&task_id) {
            record
                .state
                .waits_without_deadline
                .store(waits_without_deadline, Ordering::SeqCst);
            *lock_mutex(&record.state.current_wait) = Some(current_wait);
        }
    }

    fn arm_fd_wait(&mut self, key: WaitKey, fd_wait: Option<FdWaitRegistration>) -> io::Result<()> {
        if let Some(fd_wait) = fd_wait {
            let mut interest = None;
            if fd_wait.events & (host_io::POLLIN | host_io::POLLPRI) != 0 {
                interest = Some(IoInterest::READABLE);
            }
            if fd_wait.events & host_io::POLLOUT != 0 {
                interest = Some(
                    interest
                        .map(|current| current | IoInterest::WRITABLE)
                        .unwrap_or(IoInterest::WRITABLE),
                );
            }
            let interest = interest.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Aura runtime descriptor wait has no supported interest",
                )
            })?;
            self.reactor.add_fd(key, fd_wait.fd, interest)?;
        }
        Ok(())
    }

    fn disarm_wait(&mut self, task_id: u64) -> Option<TaskWaitRegistration> {
        self.take_wait_registration(task_id, true)
    }

    fn take_ready_wait(&mut self, task_id: u64) -> Option<TaskWaitRegistration> {
        self.take_wait_registration(task_id, false)
    }

    fn take_wait_registration(
        &mut self,
        task_id: u64,
        cancel_reactor_wait: bool,
    ) -> Option<TaskWaitRegistration> {
        let waiting = self.waiting.remove(&task_id)?;
        if let Some(record) = self.tasks.get(&task_id) {
            record
                .state
                .waits_without_deadline
                .store(false, Ordering::SeqCst);
            *lock_mutex(&record.state.current_wait) = None;
        }
        waiting
            .registration
            .unsubscribe_reactor(&waiting.subscription);
        if cancel_reactor_wait {
            if let Err(error) = self.reactor.cancel_wait(waiting.key) {
                self.record_reactor_failure("retiring a task wait", error);
            }
        }
        Some(waiting.registration)
    }

    fn record_reactor_failure(&mut self, operation: &str, error: io::Error) {
        if self.reactor_failure.is_none() {
            self.reactor_failure = Some(reactor_failure_diagnostic(operation, error));
        }
    }

    fn admit_reactor_keys(&mut self, keys: Vec<WaitKey>) {
        for &key in &keys {
            let Some(current) = self.waiting.get(&key.0) else {
                continue;
            };
            if current.key != key {
                continue;
            }
            #[cfg(test)]
            let subscription_identity = current.subscription.identity();
            let registration = self
                .take_ready_wait(key.0)
                .expect("the matching reactor wait remains registered");
            if let Some(reason) = registration.ready_reason(registration.fd_wait.is_some()) {
                #[cfg(test)]
                record_task_wait_ready_enqueue(subscription_identity);
                self.ready.push_back((key.0, reason));
            } else {
                self.arm_wait(key.0, registration);
            }
        }
        self.reactor.recycle_keys(keys);
    }

    fn admit_reactor_events_nonblocking(&mut self) -> io::Result<()> {
        let keys = self.reactor.poll_nonblocking()?;
        self.admit_reactor_keys(keys);
        Ok(())
    }

    fn admit_local_reactor_events_nonblocking(&mut self) -> io::Result<()> {
        let keys = self.reactor.poll_local_nonblocking()?;
        self.admit_reactor_keys(keys);
        Ok(())
    }

    #[cfg(test)]
    fn wait_for_external_events(&mut self) -> io::Result<()> {
        let keys = self.reactor.poll(None)?;
        self.admit_reactor_keys(keys);
        Ok(())
    }

    /// Give the oldest remote grant a turn ahead of ordinary work.
    /// At least every other turn stays FIFO, even if every task runs
    /// through its slice and a thief keeps issuing grants.
    fn next_ready_task(&mut self) -> Option<(u64, RuntimeSchedulerWakeReason)> {
        if !std::mem::take(&mut self.advanced_grant) && self.ready.len() > 1 {
            let grant = self
                .workers
                .as_ref()
                .and_then(|workers| workers.inboxes[self.worker_index].dispatches.oldest_grant());
            if let Some(id) = grant {
                if let Some(position) = self.ready.iter().position(|&(task, _)| task == id) {
                    self.advanced_grant = position != 0;
                    return self.ready.remove(position);
                }
            }
        }
        self.ready.pop_front()
    }

    fn run_worker(&mut self, root: &TaskValue) {
        let workers = self
            .workers
            .clone()
            .expect("a worker scheduler must have a coordinator");
        let shares_work = self.shares_work();
        // Set while this worker watches children it may not take yet, and so
        // counts as searching: how long it waits before its next look.
        let mut watch: Option<StdDuration> = None;
        loop {
            if shares_work {
                // Leave queued children stealable while this worker has
                // other work; take one when it runs dry or every few turns.
                // The periodic admission matters only when every worker is
                // busy; an idle or searching worker steals queued children
                // instead, so a busy worker does not hoard long jobs.
                if self.ready.is_empty() {
                    self.ready_turns_since_inbox_admission = 0;
                    self.admit_one_worker_request();
                } else if self.ready_turns_since_inbox_admission >= READY_TURNS_PER_INBOX_ADMISSION
                {
                    self.ready_turns_since_inbox_admission = 0;
                    let due = self
                        .last_starvation_admission
                        .is_none_or(|last| last.elapsed() >= QUEUED_CHILD_STARVATION_AGE);
                    if due && workers.all_workers_busy() {
                        if let Some(request) = workers
                            .take_request_older_than(self.worker_index, QUEUED_CHILD_STARVATION_AGE)
                        {
                            self.last_starvation_admission = Some(Instant::now());
                            self.admit_spawn_request(request);
                        }
                    }
                }
            } else {
                self.drain_worker_requests(true);
            }
            if let Some(diagnostic) = self.reactor_failure.take() {
                workers.fail(diagnostic);
            }
            // A worker that fails begins the shutdown itself (see `fail`),
            // so a fatal diagnostic needs no look of its own here.
            if root.is_completed() && !workers.serves_library {
                workers.begin_shutdown();
            }
            if workers.shutdown.load(Ordering::SeqCst) {
                break;
            }

            if !self.ready.is_empty() {
                self.ready_turns_since_local_reactor_poll += 1;
                self.ready_turns_since_io_reactor_poll += 1;
                let poll_result =
                    if self.ready_turns_since_io_reactor_poll >= READY_TURNS_PER_IO_REACTOR_POLL {
                        self.ready_turns_since_local_reactor_poll = 0;
                        self.ready_turns_since_io_reactor_poll = 0;
                        self.admit_reactor_events_nonblocking()
                    } else if self.ready_turns_since_local_reactor_poll
                        >= READY_TURNS_PER_LOCAL_REACTOR_POLL
                    {
                        self.ready_turns_since_local_reactor_poll = 0;
                        self.admit_local_reactor_events_nonblocking()
                    } else {
                        Ok(())
                    };
                if let Err(error) = poll_result {
                    workers.fail(reactor_failure_diagnostic("admitting ready events", error));
                    continue;
                }
                if let Some(diagnostic) = self.reactor_failure.take() {
                    workers.fail(diagnostic);
                    continue;
                }
            }

            if let Some((task_id, reason)) = self.next_ready_task() {
                if watch.take().is_some() {
                    workers.stop_searching(self.worker_index);
                }
                self.ready_turns_since_inbox_admission += 1;
                self.resume_task(task_id, reason);
                continue;
            }

            self.ready_turns_since_local_reactor_poll = 0;
            self.ready_turns_since_io_reactor_poll = 0;
            // A task on another worker often hands this one work within
            // microseconds, as each stage of a queue pipeline does.
            if shares_work {
                let worker_index = self.worker_index;
                // While a worker searches, a new stealable child needs no
                // wake system call: the searcher finds it.
                if watch.is_none() {
                    workers.searching.fetch_add(1, Ordering::SeqCst);
                }
                let mut found = self.steal_worker_requests();
                if !found && watch.is_none() {
                    workers.spin_for_stealable_work(worker_index, &self.reactor);
                    found = self.steal_worker_requests();
                }
                if found {
                    // So parallelism keeps ramping up while more is queued.
                    watch = None;
                    workers.stop_searching(worker_index);
                    continue;
                }
                // One worker watches the children that are too young to
                // steal. It still counts as searching, so their parent makes
                // no wake system call for each. The longer they come and go
                // without one to steal, the less often it looks.
                if workers.searching.load(Ordering::SeqCst) == 1 {
                    if let Some(wait) = workers.stealable_in(worker_index) {
                        let pause = watch.unwrap_or(NEWEST_CHILD_STEAL_AGE);
                        watch = Some((pause * 2).min(QUEUED_CHILD_STEAL_AGE));
                        match self.reactor.poll(Some(wait.max(pause))) {
                            Ok(keys) => self.admit_reactor_keys(keys),
                            Err(error) => {
                                workers.fail(reactor_failure_diagnostic("waiting", error));
                            }
                        }
                        continue;
                    }
                }
                watch = None;
                // Count as parked before leaving the searchers, so a push
                // always sees this worker in one of the two.
                workers.park(worker_index);
                let last_searcher = workers.searching.fetch_sub(1, Ordering::SeqCst) == 1;
                // A child queued after the steal above either saw the flag
                // and woke this worker, or is seen here. Another searcher
                // that is left looks itself before it parks.
                if (last_searcher && workers.stealable_in(worker_index).is_some())
                    || workers.inboxes[worker_index].queued.load(Ordering::SeqCst) > 0
                    || workers.shutdown.load(Ordering::SeqCst)
                {
                    workers.unpark(worker_index);
                    continue;
                }
            } else {
                self.reactor.spin_for_notification(WORKER_IDLE_SPIN);
            }
            let max_wait = trim_idle_task_stack_pool().then_some(TASK_STACK_POOL_TRIM_INTERVAL);
            let polled = self.reactor.poll(max_wait);
            if shares_work {
                workers.unpark(self.worker_index);
            }
            match polled {
                Ok(keys) => self.admit_reactor_keys(keys),
                Err(error) => workers.fail(reactor_failure_diagnostic("waiting", error)),
            }
        }

        self.retire_all_tasks();
        workers.mark_cleanup_complete(self.worker_index);
        loop {
            self.drain_worker_requests(false);
            if workers.cleanup_is_globally_complete() {
                workers.notify_all_workers();
                break;
            }
            let _ = self.reactor.poll(Some(StdDuration::from_millis(10)));
        }
    }

    fn retire_all_tasks(&mut self) {
        // In task order, as the tasks retire below.
        let mut task_ids: Vec<_> = self.waiting.keys().copied().collect();
        task_ids.sort_unstable();
        for task_id in task_ids {
            self.disarm_wait(task_id);
        }
        self.drain_spawn_requests();
        // Cancelling a task can start others, which retire in the next round.
        while !self.tasks.is_empty() {
            let mut task_ids: Vec<_> = self.tasks.keys().copied().collect();
            task_ids.sort_unstable();
            for task_id in task_ids {
                if let Some(record) = self.tasks.remove(&task_id) {
                    self.cancel_task_record(task_id, record);
                    self.drain_spawn_requests();
                }
            }
        }
    }

    fn cancel_task_record(&mut self, task_id: u64, mut record: LightweightTaskRecord) {
        // Revoke a queued C call or join a running call before freeing
        // its arguments, including frames inside a suspended generator.
        drop(record.context.foreign_borrow.take());
        record
            .state
            .waits_without_deadline
            .store(false, Ordering::SeqCst);
        *lock_mutex(&record.state.current_wait) = None;
        *lock_mutex(&record.state.join_dependencies) = None;
        let _guard = enter_lightweight_task_context(&record.context);
        record.context.yielder.set(std::ptr::null());
        if let Some(cleanup) = record.forced_exit_cleanup.take() {
            if record.coroutine.started() {
                // Direct-backend frames cannot be crossed by a Rust unwind.
                unsafe {
                    record.coroutine.force_reset();
                }
            } else {
                // Before its first resume the coroutine contains only the
                // owned initial closure, so release those captures normally.
                record.coroutine.force_unwind();
            }
            cleanup();
        } else {
            record.coroutine.force_unwind();
        }
        self.drain_spawn_requests();
        self.complete_task(task_id, &record.state, TaskExecutionResult::Cancelled);
        retire_lightweight_task_record(record);
    }
}

/// Drops a finished task's record in field order and returns its stack to
/// this worker's pool once the coroutine has ended.
fn retire_lightweight_task_record(record: LightweightTaskRecord) {
    let LightweightTaskRecord {
        remaining: _,
        preempted: _,
        state,
        context,
        coroutine,
        forced_exit_cleanup,
        stack_bounds: _,
        stack_size,
        stack_home,
    } = record;
    drop(state);
    drop(context);
    if coroutine.done() {
        recycle_task_stack(PooledTaskStack {
            stack: coroutine.into_stack(),
            size: stack_size,
            home: stack_home,
        });
    } else {
        drop(coroutine);
    }
    drop(forced_exit_cleanup);
}

impl Drop for LightweightTaskScheduler {
    fn drop(&mut self) {
        // Root completion and reactor failures may leave structured children
        // suspended. Retire every admitted or prepared request explicitly so
        // no task handle stays Running and direct-task external state is never
        // abandoned.
        self.retire_all_tasks();
    }
}

fn enqueue_lightweight_task<R>(
    cancellation: Option<CancellationContext>,
    stack_size: Option<usize>,
    result_is_repeatable: bool,
    entry: LightweightTaskEntry,
    forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
    register_before_submit: R,
) -> std::result::Result<TaskValue, Diagnostic>
where
    R: FnOnce(&TaskValue),
{
    let Some((spawn_target, owner)) = with_current_lightweight_task_context(|context| {
        if let Some(workers) = &context.workers {
            workers.started_tasks.fetch_add(1, Ordering::SeqCst);
        }
        (context.spawn_target.clone(), context.worker_index.get())
    }) else {
        return Err(Diagnostic::new(
            "lightweight Aura task start requires an active task scheduler",
        ));
    };
    let (task, request) = prepare_lightweight_task(
        cancellation,
        stack_size,
        result_is_repeatable,
        entry,
        forced_exit_cleanup,
    )?;
    register_before_submit(&task);
    spawn_target.submit(owner, request);
    Ok(task)
}

pub fn spawn_lightweight_task<F>(entry: F) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
{
    enqueue_lightweight_task(None, None, true, Box::new(entry), None, |_| {})
}

#[cfg(test)]
pub fn spawn_lightweight_task_with_result_repeatability<F>(
    result_is_repeatable: bool,
    entry: F,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
{
    enqueue_lightweight_task(
        None,
        None,
        result_is_repeatable,
        Box::new(entry),
        None,
        |_| {},
    )
}

pub fn spawn_lightweight_task_with_result_repeatability_registered<F, R>(
    result_is_repeatable: bool,
    entry: F,
    register_before_submit: R,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    R: FnOnce(&TaskValue),
{
    enqueue_lightweight_task(
        None,
        None,
        result_is_repeatable,
        Box::new(entry),
        None,
        register_before_submit,
    )
}

#[cfg(test)]
pub fn spawn_lightweight_task_with_stack<F>(
    stack_size: usize,
    entry: F,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
{
    enqueue_lightweight_task(None, Some(stack_size), true, Box::new(entry), None, |_| {})
}

#[cfg(test)]
pub fn spawn_lightweight_task_with_stack_and_result_repeatability<F>(
    stack_size: usize,
    result_is_repeatable: bool,
    entry: F,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
{
    enqueue_lightweight_task(
        None,
        Some(stack_size),
        result_is_repeatable,
        Box::new(entry),
        None,
        |_| {},
    )
}

pub fn spawn_lightweight_task_with_stack_and_result_repeatability_registered<F, R>(
    stack_size: usize,
    result_is_repeatable: bool,
    entry: F,
    register_before_submit: R,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    R: FnOnce(&TaskValue),
{
    enqueue_lightweight_task(
        None,
        Some(stack_size),
        result_is_repeatable,
        Box::new(entry),
        None,
        register_before_submit,
    )
}

/// The flags a task sets for its groups when it ends, each of them once. A
/// group registers one or two flags per kind, which are kept in place.
#[derive(Default)]
struct GroupWakeFlags {
    first: [Option<Arc<RuntimeWakeSignal>>; 2],
    more: Vec<Arc<RuntimeWakeSignal>>,
}

impl GroupWakeFlags {
    fn add(&mut self, flag: &Arc<RuntimeWakeSignal>) {
        for slot in &mut self.first {
            match slot {
                Some(known) if Arc::ptr_eq(known, flag) => return,
                Some(_) => {}
                None => {
                    *slot = Some(flag.clone());
                    return;
                }
            }
        }
        if !self.more.iter().any(|known| Arc::ptr_eq(known, flag)) {
            self.more.push(flag.clone());
        }
    }

    /// Sets every flag, and returns whether there was one.
    fn set_all(&self) -> bool {
        let mut any = false;
        for flag in self.first.iter().flatten().chain(&self.more) {
            flag.store(true, Ordering::SeqCst);
            any = true;
        }
        any
    }
}

/// Tells the groups of a task that has failed. A task completes once, and a
/// flag registered later is set at once, so the flags are not needed again.
fn notify_group_failure_wake_flags(task_state: &TaskState) {
    let flags = std::mem::take(&mut *lock_mutex(&task_state.group_failure_wake_flags));
    if flags.set_all() {
        notify_runtime_scheduler_if_started();
    }
}

fn notify_group_completion_wake_flags(task_state: &TaskState) {
    let flags = std::mem::take(&mut *lock_mutex(&task_state.group_completion_wake_flags));
    if flags.set_all() {
        notify_runtime_scheduler_if_started();
    }
}

pub fn spawn_lightweight_task_with_cancellation<F>(
    cancellation: CancellationContext,
    entry: F,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
{
    enqueue_lightweight_task(
        Some(cancellation),
        None,
        true,
        Box::new(entry),
        None,
        |_| {},
    )
}

/// Starts a task whose generated stack must be reset instead of force-unwound.
///
/// # Safety
///
/// On a forced exit, every resource that cannot safely be abandoned with the
/// coroutine stack must be owned and released by `forced_exit_cleanup`. The
/// callback must not panic: scheduler teardown relies on it completing so the
/// remaining task records can also be retired.
#[cfg(test)]
pub unsafe fn spawn_lightweight_task_with_cancellation_and_forced_exit_cleanup<F, C>(
    cancellation: CancellationContext,
    entry: F,
    forced_exit_cleanup: C,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    C: FnOnce() + Send + 'static,
{
    unsafe {
        spawn_lightweight_task_with_cancellation_and_forced_exit_cleanup_and_stack(
            cancellation,
            None,
            entry,
            forced_exit_cleanup,
        )
    }
}

/// Starts a generated task with an optional explicit stack size.
///
/// # Safety
///
/// This has the same forced-exit ownership requirements as
/// `spawn_lightweight_task_with_cancellation_and_forced_exit_cleanup`.
#[cfg(test)]
pub unsafe fn spawn_lightweight_task_with_cancellation_and_forced_exit_cleanup_and_stack<F, C>(
    cancellation: CancellationContext,
    stack_size: Option<usize>,
    entry: F,
    forced_exit_cleanup: C,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    C: FnOnce() + Send + 'static,
{
    enqueue_lightweight_task(
        Some(cancellation),
        stack_size,
        true,
        Box::new(entry),
        Some(Box::new(forced_exit_cleanup)),
        |_| {},
    )
}

/// Starts a generated task whose result-observation repeatability is known by
/// the compiler and whose generated stack must be reset on forced exit.
///
/// # Safety
///
/// This has the same forced-exit ownership requirements as
/// `spawn_lightweight_task_with_cancellation_and_forced_exit_cleanup`.
#[cfg(test)]
pub unsafe fn spawn_lightweight_task_with_cancellation_and_forced_exit_cleanup_and_stack_and_result_repeatability<
    F,
    C,
>(
    cancellation: CancellationContext,
    stack_size: Option<usize>,
    result_is_repeatable: bool,
    entry: F,
    forced_exit_cleanup: C,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    C: FnOnce() + Send + 'static,
{
    enqueue_lightweight_task(
        Some(cancellation),
        stack_size,
        result_is_repeatable,
        Box::new(entry),
        Some(Box::new(forced_exit_cleanup)),
        |_| {},
    )
}

#[allow(clippy::missing_safety_doc)]
pub unsafe fn spawn_lightweight_task_with_cancellation_and_forced_exit_cleanup_and_stack_and_result_repeatability_registered<
    F,
    C,
    R,
>(
    cancellation: CancellationContext,
    stack_size: Option<usize>,
    result_is_repeatable: bool,
    entry: F,
    forced_exit_cleanup: C,
    register_before_submit: R,
) -> std::result::Result<TaskValue, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    C: FnOnce() + Send + 'static,
    R: FnOnce(&TaskValue),
{
    enqueue_lightweight_task(
        Some(cancellation),
        stack_size,
        result_is_repeatable,
        Box::new(entry),
        Some(Box::new(forced_exit_cleanup)),
        register_before_submit,
    )
}

fn run_lightweight_root_task_on_workers_with_faults(
    worker_count: usize,
    entry: LightweightTaskEntry,
    forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
    faults: LightweightWorkerFaults,
) -> std::result::Result<Value, Diagnostic> {
    run_lightweight_root_task_on_coordinator(
        LightweightWorkerCoordinator::new(worker_count),
        entry,
        forced_exit_cleanup,
        faults,
        false,
    )
}

/// Runs `entry` as the root task on the workers of `workers`, and returns
/// once every worker has stopped.
fn run_lightweight_root_task_on_coordinator(
    workers: Arc<LightweightWorkerCoordinator>,
    entry: LightweightTaskEntry,
    forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
    faults: LightweightWorkerFaults,
    inline_worker: bool,
) -> std::result::Result<Value, Diagnostic> {
    let worker_count = workers.inboxes.len();
    // The root task runs the whole program. Child tasks keep the small
    // documented default (overridable per start), but the entry's interpreter
    // frames must never hit a coroutine guard page before the call-depth
    // diagnostic can fire, so the root reserves a generous lazily committed
    // stack.
    let (root, request) = prepare_lightweight_task(
        None,
        Some(root_task_stack_size()),
        true,
        entry,
        forced_exit_cleanup,
    )?;
    workers.submit(request);

    let mut threads = Vec::with_capacity(worker_count);
    let mut failed_spawn_at = None;
    for worker_index in 0..worker_count {
        let workers_for_thread = workers.clone();
        let root_for_thread = root.clone();
        let work = move || {
            let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                if faults.should_panic_worker(worker_index) {
                    panic!("injected Aura worker panic");
                }
                match LightweightTaskScheduler::new_for_worker(
                    worker_index,
                    workers_for_thread.clone(),
                    faults,
                ) {
                    Ok(mut scheduler) => scheduler.run_worker(&root_for_thread),
                    Err(error) => {
                        workers_for_thread.fail(error);
                        while let Some(request) = workers_for_thread.take_request(worker_index) {
                            if let Some(diagnostic) = cancel_unadmitted_lightweight_task(request) {
                                workers_for_thread.fail(diagnostic);
                            }
                        }
                        workers_for_thread.mark_cleanup_complete(worker_index);
                        while !workers_for_thread.cleanup_is_globally_complete() {
                            while let Some(request) = workers_for_thread.take_request(worker_index)
                            {
                                if let Some(diagnostic) =
                                    cancel_unadmitted_lightweight_task(request)
                                {
                                    workers_for_thread.fail(diagnostic);
                                }
                            }
                            thread::yield_now();
                        }
                    }
                }
            }));
            if let Err(payload) = outcome {
                workers_for_thread.fail(Diagnostic::new(format!(
                    "internal error: Aura worker {worker_index} panicked: {}",
                    task_panic_message(&*payload)
                )));
                while let Some(request) = workers_for_thread.take_request(worker_index) {
                    if let Some(diagnostic) = cancel_unadmitted_lightweight_task(request) {
                        workers_for_thread.fail(diagnostic);
                    }
                }
                workers_for_thread.mark_cleanup_complete(worker_index);
                while !workers_for_thread.cleanup_is_globally_complete() {
                    while let Some(request) = workers_for_thread.take_request(worker_index) {
                        if let Some(diagnostic) = cancel_unadmitted_lightweight_task(request) {
                            workers_for_thread.fail(diagnostic);
                        }
                    }
                    thread::yield_now();
                }
            }
        };
        if inline_worker {
            debug_assert_eq!(worker_count, 1);
            work();
            break;
        }
        let spawn_result = if let Some(error) = faults.thread_spawn_error(worker_index) {
            Err(error)
        } else {
            thread::Builder::new()
                .name(format!("aura-worker-{worker_index}"))
                .spawn(work)
        };
        match spawn_result {
            Ok(worker) => threads.push(worker),
            Err(error) => {
                workers.fail(Diagnostic::coded(
                    "AU4005",
                    format!("failed to start Aura worker {worker_index}: {error}"),
                ));
                failed_spawn_at = Some(worker_index);
                break;
            }
        }
    }

    if let Some(first_missing) = failed_spawn_at {
        for worker_index in first_missing..worker_count {
            workers.mark_cleanup_complete(worker_index);
        }
        while !workers.cleanup_is_globally_complete() {
            for worker_index in first_missing..worker_count {
                while let Some(request) = workers.take_request(worker_index) {
                    if let Some(diagnostic) = cancel_unadmitted_lightweight_task(request) {
                        workers.fail(diagnostic);
                    }
                }
            }
            thread::yield_now();
        }
    }

    for worker in threads {
        if let Err(payload) = worker.join() {
            workers.fail(Diagnostic::new(format!(
                "internal error: Aura worker thread panicked: {}",
                task_panic_message(&*payload)
            )));
        }
    }

    if let Some(diagnostic) = workers.fatal_diagnostic() {
        return Err(diagnostic);
    }
    match root.completed_result() {
        Some(TaskExecutionResult::Ready(result)) => result,
        Some(TaskExecutionResult::Cancelled) => {
            Err(Diagnostic::new("root Aura task was cancelled"))
        }
        None => Err(Diagnostic::new(
            "internal error: Aura workers stopped before the root task completed",
        )),
    }
}

fn run_lightweight_root_task_on_workers(
    worker_count: usize,
    entry: LightweightTaskEntry,
    forced_exit_cleanup: Option<Box<dyn FnOnce() + Send>>,
) -> std::result::Result<Value, Diagnostic> {
    run_lightweight_root_task_on_workers_with_faults(
        worker_count,
        entry,
        forced_exit_cleanup,
        LightweightWorkerFaults::default(),
    )
}

#[cfg(test)]
pub fn run_lightweight_root_task_with_worker_count<F>(
    worker_count: usize,
    entry: F,
) -> std::result::Result<Value, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
{
    install_lightweight_task_panic_hook();
    if worker_count == 0 {
        return Err(Diagnostic::coded(
            "AU4006",
            "Aura runtime requires at least one worker",
        ));
    }
    run_lightweight_root_task_on_workers(worker_count, Box::new(entry), None)
}

#[path = "runtime_value_library.rs"]
pub mod library;

pub fn run_lightweight_root_task<F>(entry: F) -> std::result::Result<Value, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
{
    crate::runtime_config::validate_runtime_configuration()?;
    install_lightweight_task_panic_hook();
    run_lightweight_root_task_on_workers(lightweight_worker_count()?, Box::new(entry), None)
}

/// Runs a generated root task whose stack must be reset on forced exit.
///
/// The cleanup is deliberately not a language cleanup thunk: it may only
/// discard externalized direct-runtime state and release host-owned state.
///
/// # Safety
///
/// On a forced exit, every resource that cannot safely be abandoned with the
/// coroutine stack must be owned and released by `forced_exit_cleanup`. The
/// callback must not panic: scheduler teardown relies on it completing so the
/// remaining task records can also be retired.
pub unsafe fn run_lightweight_root_task_with_forced_exit_cleanup<F, C>(
    entry: F,
    forced_exit_cleanup: C,
) -> std::result::Result<Value, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    C: FnOnce() + Send + 'static,
{
    unsafe { run_native_root_task(false, entry, forced_exit_cleanup) }
}

/// # Safety
///
/// Same cleanup requirements as `run_lightweight_root_task_with_forced_exit_cleanup`.
/// A serial entry runs on its own runtime thread with no active scheduler.
pub(crate) unsafe fn run_native_root_task<F, C>(
    serial: bool,
    entry: F,
    forced_exit_cleanup: C,
) -> std::result::Result<Value, Diagnostic>
where
    F: FnOnce() -> std::result::Result<Value, Diagnostic> + Send + 'static,
    C: FnOnce() + Send + 'static,
{
    crate::runtime_config::validate_runtime_configuration()?;
    install_lightweight_task_panic_hook();
    // Keep the coroutine, reactor, cancellation and teardown paths. A
    // program that cannot start children has no work for other workers.
    if serial && std::env::var_os("AURA_WORKERS").is_none() {
        return run_lightweight_root_task_on_coordinator(
            LightweightWorkerCoordinator::new(1),
            Box::new(entry),
            Some(Box::new(forced_exit_cleanup)),
            LightweightWorkerFaults::default(),
            true,
        );
    }
    run_lightweight_root_task_on_workers(
        lightweight_worker_count()?,
        Box::new(entry),
        Some(Box::new(forced_exit_cleanup)),
    )
}

impl PartialEq for VecValue {
    fn eq(&self, other: &Self) -> bool {
        self.elements == other.elements
    }
}

impl PartialEq for SetValue {
    fn eq(&self, other: &Self) -> bool {
        self.elements.len() == other.elements.len()
            && self
                .elements
                .iter()
                .all(|element| other.elements.contains_key(element))
    }
}

impl PartialEq for MapValue {
    fn eq(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .all(|(key, value)| other.entries.value_of(key) == Some(value))
    }
}

impl Clone for Value {
    fn clone(&self) -> Self {
        // A variant kept in its layout copies its block, and its payload
        // boxes copy their values.
        if let Value::EnumVariant(variant) = self {
            if matches!(
                variant.payloads,
                VariantPayloads::Typed(_) | VariantPayloads::Json(_)
            ) {
                return Value::EnumVariant(variant.clone());
            }
        }
        // A variant whose payloads are all leaves, such as `Lookup.Found(3)`
        // or `json.Value.Int(3)`, has no tree to walk.
        if let Value::EnumVariant(variant) = self {
            if variant.payloads.copy_flat(is_clone_leaf) {
                return Value::EnumVariant(EnumVariantValue {
                    enum_name: variant.enum_name.clone(),
                    variant_name: variant.variant_name.clone(),
                    payloads: variant.payloads.clone(),
                });
            }
        }
        // A variant whose collections share their storage on clone, such as
        // `json.Value.Object(fields)`, copies only its payload list.
        if let Value::EnumVariant(EnumVariantValue {
            enum_name,
            variant_name,
            payloads: VariantPayloads::Values(payloads),
        }) = self
        {
            if payloads
                .iter()
                .all(|payload| is_clone_leaf(payload) || shares_collection_storage(payload))
            {
                return Value::EnumVariant(EnumVariantValue {
                    enum_name: enum_name.clone(),
                    variant_name: variant_name.clone(),
                    payloads: VariantPayloads::Values(payloads.clone()),
                });
            }
        }

        match self {
            Self::Int(value) => Self::Int(*value),
            Self::Float(value) => Self::Float(*value),
            Self::Bool(value) => Self::Bool(*value),
            Self::String(value) => Self::String(value.clone()),
            Self::Tuple(value) => Self::Tuple(value.clone()),
            Self::Vec(value) => {
                representation_stats::note_cloned_elements(value.elements.len());
                Self::Vec(value.clone())
            }
            Self::Array(value) => Self::Array(value.clone()),
            Self::Set(value) => {
                representation_stats::note_cloned_elements(value.elements.len());
                Self::Set(value.clone())
            }
            Self::Map(value) => {
                representation_stats::note_cloned_elements(value.entries.len());
                Self::Map(value.clone())
            }
            Self::Duration(value) => Self::Duration(*value),
            Self::Rng(value) => Self::Rng(value.clone()),
            Self::Generator(value) => Self::Generator(value.clone()),
            Self::Range(value) => Self::Range(value.clone()),
            Self::ModuleNamespace(value) => Self::ModuleNamespace(value.clone()),
            Self::Function(value) => Self::Function(value.clone()),
            Self::Unit => Self::Unit,
            Self::CollectionStore(state) => Self::CollectionStore(state.clone()),
            Self::FfiHandle(value) => Self::FfiHandle(value.clone()),
            Self::Instance(value) => {
                // Cloning an immutable Trap shares its snapshot. Counting
                // its fields would format the diagnostic without a reader.
                if !matches!(value.fields, InstanceFields::Recovered(_)) {
                    representation_stats::note_cloned_elements(value.fields.len());
                }
                Self::Instance(value.clone())
            }
            Self::EnumVariant(value) => Self::EnumVariant(value.clone()),
            Self::Union(value) => Self::Union(value.clone()),
            Self::Channel(value) => Self::Channel(value.clone()),
            Self::Task(value) => Self::Task(value.clone()),
            Self::TaskGroup(value) => Self::TaskGroup(value.clone()),
            Self::TraitObject(object) => Self::TraitObject(Box::new(TraitObjectValue {
                held: Arc::clone(&object.held),
                value: object.value.clone(),
            })),
            Self::File(value) => Self::File(value.clone()),
            Self::TcpListener(value) => Self::TcpListener(value.clone()),
            Self::TcpStream(value) => Self::TcpStream(value.clone()),
            Self::UdpSocket(value) => Self::UdpSocket(value.clone()),
            Self::UdpDatagram(value) => Self::UdpDatagram(value.clone()),
            Self::HttpListener(value) => Self::HttpListener(value.clone()),
            Self::HttpExchange(value) => Self::HttpExchange(value.clone()),
            Self::HttpResponse(value) => Self::HttpResponse(value.clone()),
            Self::Tensor(value) => Self::Tensor(value.clone()),
            Self::Sync(value) => Self::Sync(value.clone()),
            Self::WebSocketListener(value) => Self::WebSocketListener(value.clone()),
            Self::WebSocket(value) => Self::WebSocket(value.clone()),
            Self::ProcessChild(value) => Self::ProcessChild(value.clone()),
            Self::ProcessPipe(value) => Self::ProcessPipe(value.clone()),
            Self::ProcessCompleted(value) => Self::ProcessCompleted(value.clone()),
            Self::ProcessSupervisor(value) => Self::ProcessSupervisor(value.clone()),
            Self::UnixListener(value) => Self::UnixListener(value.clone()),
            Self::UnixStream(value) => Self::UnixStream(value.clone()),
            Self::TlsListener(value) => Self::TlsListener(value.clone()),
            Self::TlsStream(value) => Self::TlsStream(value.clone()),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Int(left), Value::Int(right)) => left == right,
            (Value::Duration(left), Value::Duration(right)) => left == right,
            (Value::Float(left), Value::Float(right)) => left == right,
            (Value::Bool(left), Value::Bool(right)) => left == right,
            (Value::String(left), Value::String(right)) => left == right,
            (Value::Tuple(left), Value::Tuple(right)) => left == right,
            (Value::Vec(left), Value::Vec(right)) => left == right,
            (Value::Array(left), Value::Array(right)) => left == right,
            (Value::Set(left), Value::Set(right)) => left == right,
            (Value::Map(left), Value::Map(right)) => left == right,
            (Value::Rng(left), Value::Rng(right)) => left == right,
            (Value::CollectionStore(left), Value::CollectionStore(right)) => left == right,
            (Value::Generator(left), Value::Generator(right)) => left == right,
            (Value::Range(left), Value::Range(right)) => left == right,
            (Value::ModuleNamespace(left), Value::ModuleNamespace(right)) => left == right,
            (Value::Function(left), Value::Function(right)) => left == right,
            (Value::Unit, Value::Unit) => true,
            (Value::Instance(left), Value::Instance(right)) => left == right,
            (Value::EnumVariant(left), Value::EnumVariant(right)) => left == right,
            (Value::Channel(left), Value::Channel(right)) => left == right,
            (Value::Task(left), Value::Task(right)) => left == right,
            (Value::TaskGroup(left), Value::TaskGroup(right)) => left == right,
            (Value::File(left), Value::File(right)) => left == right,
            (Value::TcpListener(left), Value::TcpListener(right)) => left == right,
            (Value::TcpStream(left), Value::TcpStream(right)) => left == right,
            (Value::UdpSocket(left), Value::UdpSocket(right)) => left == right,
            (Value::UdpDatagram(left), Value::UdpDatagram(right)) => left == right,
            (Value::HttpListener(left), Value::HttpListener(right)) => left == right,
            (Value::HttpExchange(left), Value::HttpExchange(right)) => left == right,
            (Value::HttpResponse(left), Value::HttpResponse(right)) => left == right,
            (Value::Tensor(left), Value::Tensor(right)) => left == right,
            (Value::Sync(left), Value::Sync(right)) => left == right,
            (Value::WebSocketListener(left), Value::WebSocketListener(right)) => left == right,
            (Value::WebSocket(left), Value::WebSocket(right)) => left == right,
            (Value::ProcessChild(left), Value::ProcessChild(right)) => left == right,
            (Value::ProcessPipe(left), Value::ProcessPipe(right)) => left == right,
            (Value::ProcessCompleted(left), Value::ProcessCompleted(right)) => left == right,
            (Value::ProcessSupervisor(left), Value::ProcessSupervisor(right)) => left == right,
            (Value::UnixListener(left), Value::UnixListener(right)) => left == right,
            (Value::UnixStream(left), Value::UnixStream(right)) => left == right,
            (Value::TlsListener(left), Value::TlsListener(right)) => left == right,
            (Value::TlsStream(left), Value::TlsStream(right)) => left == right,
            // Union equality is active-member equality (ADR-0052 A6, Q6 B):
            // the same member identity and equal payloads, regardless of the
            // union each side was built with. A bare member value compares
            // through the same rule, which is the comparison-only injection
            // the checker admits without allocating a union box.
            (Value::Union(_), _) | (_, Value::Union(_)) => {
                crate::union_runtime::union_values_equal(self, other)
            }
            _ => false,
        }
    }
}

impl Value {
    pub fn render(&self) -> String {
        match self.render_inner(None, None) {
            Ok(rendered) => rendered,
            Err(_) => unreachable!("structural rendering without a display hook cannot fail"),
        }
    }

    /// Renders the value, asking `hook` first at every class instance and
    /// enum variant, including the value itself. A hook that returns text
    /// replaces that node's structural rendering; an error stops rendering.
    pub fn render_with_display(&self, hook: &mut DisplayHook<'_>) -> Result<String> {
        self.render_inner(Some(hook), None)
    }

    /// Renders the value as [`Self::render`] does, or with `hook` as
    /// [`Self::render_with_display`] does, and spells each `float32` field
    /// and payload `slots` names with its `float32` digits.
    pub fn render_with_slots(
        &self,
        hook: Option<&mut DisplayHook<'_>>,
        slots: &Float32Slots,
    ) -> Result<String> {
        self.render_inner(hook, Some(slots))
    }

    fn render_inner(
        &self,
        mut hook: Option<&mut DisplayHook<'_>>,
        slots: Option<&Float32Slots>,
    ) -> Result<String> {
        // Keep one copy of the buffer growth and append code for all
        // the fixed labels of opaque runtime handles.
        #[inline(never)]
        fn append_label(output: &mut String, label: &str) {
            output.push_str(label);
        }

        enum RenderAction<'a> {
            Value(&'a Value),
            /// A field an instance keeps inline in its layout, read out of
            /// it. It renders on its own, since nothing borrows from it.
            Owned(Value),
            Text(&'a str),
            Static(&'static str),
            Float32(f32),
        }

        /// Renders `value`, held where its static type is `ty`. A `float32`
        /// is stored widened to `float64`, so the enclosing value's type
        /// says to render its shortest `float32` spelling, as `print` does.
        fn typed<'a>(value: &'a Value, ty: &Type) -> RenderAction<'a> {
            match value {
                Value::Float(number) if is_float32_type(ty) => {
                    RenderAction::Float32(*number as f32)
                }
                _ => RenderAction::Value(value),
            }
        }

        /// Renders a field of an instance, as `slot_action` does.
        fn field_action(value: FieldRead<'_>, float32: bool) -> RenderAction<'_> {
            match value {
                FieldRead::Borrowed(value) => slot_action(Cow::Borrowed(value), float32),
                FieldRead::Owned(value) => slot_action(Cow::Owned(value), float32),
                // The payload renders where the field keeps it. It lies in
                // a box, so it is no `float32`.
                FieldRead::Lent(lent) => RenderAction::Value(lent.payload()),
            }
        }

        /// Renders a field or payload, `float32` says whether its type is
        /// `float32`.
        fn slot_action(value: Cow<'_, Value>, float32: bool) -> RenderAction<'_> {
            match value {
                Cow::Borrowed(Value::Float(number)) if float32 => {
                    RenderAction::Float32(*number as f32)
                }
                Cow::Owned(Value::Float(number)) if float32 => RenderAction::Float32(number as f32),
                Cow::Borrowed(value) => RenderAction::Value(value),
                Cow::Owned(value) => RenderAction::Owned(value),
            }
        }

        let mut rendered = String::new();
        let mut owned: Vec<Box<Value>> = Vec::new();
        let mut actions = vec![RenderAction::Value(self)];
        while let Some(action) = actions.pop() {
            match action {
                RenderAction::Text(text) | RenderAction::Static(text) => {
                    rendered.push_str(text);
                }
                RenderAction::Float32(number) => rendered.push_str(&render_float32(number)),
                RenderAction::Owned(value) => {
                    // Rendered in this loop, not by a nested call, so a deep
                    // value read out of typed storage, such as a nested
                    // `json.Value`, needs no stack per level.
                    owned.push(Box::new(value));
                    let value: &Value = owned.last().expect("value was just kept");
                    // SAFETY: the value lives in a box of its own, whose heap
                    // address stays put while `owned` grows. `owned` is never
                    // shrunk, is declared before `actions` and so outlives
                    // it, and no borrow of it leaves this function.
                    let value: &Value = unsafe { &*std::ptr::from_ref(value) };
                    actions.push(RenderAction::Value(value));
                }
                RenderAction::Value(value) => {
                    if let Some(hook) = hook.as_mut() {
                        let nominal = match value {
                            Value::Instance(instance) => Some(instance.class_name.as_str()),
                            Value::EnumVariant(variant) => Some(variant.enum_name.as_str()),
                            _ => None,
                        };
                        if let Some(text) =
                            nominal.and_then(|name| hook(nominal_runtime_base_name(name), value))
                        {
                            rendered.push_str(&text?);
                            continue;
                        }
                    }
                    match value {
                        Value::Int(_) | Value::Float(_) | Value::Bool(_) => {
                            render_scalar(value, &mut rendered);
                        }
                        Value::String(value) => rendered.push_str(value),
                        Value::Tuple(tuple) => {
                            rendered.push('(');
                            actions.push(RenderAction::Static(")"));
                            if tuple.elements.len() == 1 {
                                actions.push(RenderAction::Static(","));
                            }
                            for (index, value) in tuple.elements.iter().enumerate().rev() {
                                actions.push(match tuple.element_types.get(index) {
                                    Some(ty) => typed(value, ty),
                                    None => RenderAction::Value(value),
                                });
                                if index > 0 {
                                    actions.push(RenderAction::Static(", "));
                                }
                            }
                        }
                        Value::Vec(values)
                            if matches!(
                                values.elements,
                                ListElements::Typed(_) | ListElements::Instances(_)
                            ) =>
                        {
                            // Records kept in place are read out one by one
                            // and rendered in this loop, however deep.
                            rendered.push('[');
                            actions.push(RenderAction::Static("]"));
                            let float32 = values.holds_float32();
                            for (index, value) in values.elements.iter().enumerate().rev() {
                                actions.push(slot_action(value, float32));
                                if index > 0 {
                                    actions.push(RenderAction::Static(", "));
                                }
                            }
                        }
                        Value::Vec(values) if values.elements.value_refs().is_none() => {
                            // Scalars render the same with or without a hook.
                            // A record a typed list keeps in place renders
                            // as its value does.
                            rendered.push('[');
                            let float32 = values.holds_float32();
                            for (index, value) in values.elements.iter().enumerate() {
                                if index > 0 {
                                    rendered.push_str(", ");
                                }
                                match &*value {
                                    Value::Float(number) if float32 => {
                                        rendered.push_str(&render_float32(*number as f32))
                                    }
                                    value => {
                                        if !render_scalar(value, &mut rendered) {
                                            rendered.push_str(
                                                &value.render_inner(hook.as_deref_mut(), slots)?,
                                            );
                                        }
                                    }
                                }
                            }
                            rendered.push(']');
                        }
                        Value::Vec(values) => {
                            rendered.push('[');
                            actions.push(RenderAction::Static("]"));
                            let elements = values.elements.value_refs().unwrap_or_default();
                            for (index, value) in elements.enumerate().rev() {
                                actions.push(typed(value, &values.element_type));
                                if index > 0 {
                                    actions.push(RenderAction::Static(", "));
                                }
                            }
                        }
                        Value::Array(array) => rendered.push_str(&array.render()),
                        Value::Set(values) => {
                            if values.elements.is_empty() {
                                rendered.push_str("set()");
                                continue;
                            }
                            rendered.push('{');
                            actions.push(RenderAction::Static("}"));
                            for (index, value) in values.elements.iter().enumerate().rev() {
                                actions.push(typed(value, &values.element_type));
                                if index > 0 {
                                    actions.push(RenderAction::Static(", "));
                                }
                            }
                        }
                        Value::Map(map) => {
                            rendered.push('{');
                            actions.push(RenderAction::Static("}"));
                            for (index, (key, value)) in map.entries.iter().enumerate().rev() {
                                actions.push(typed(value, &map.value_type));
                                actions.push(RenderAction::Static(": "));
                                actions.push(typed(key, &map.key_type));
                                if index > 0 {
                                    actions.push(RenderAction::Static(", "));
                                }
                            }
                        }
                        Value::Duration(value) => rendered.push_str(&render_duration(*value)),
                        Value::Rng(_) => append_label(&mut rendered, "<rng>"),
                        Value::CollectionStore(_) => {
                            append_label(&mut rendered, "<collection storage>")
                        }
                        Value::Generator(_) => append_label(&mut rendered, "<generator>"),
                        Value::Range(range) => {
                            if range.step == 1 {
                                rendered
                                    .push_str(&format!("range({}, {})", range.start, range.end));
                            } else {
                                rendered.push_str(&format!(
                                    "range({}, {}, {})",
                                    range.start, range.end, range.step
                                ));
                            }
                        }
                        Value::ModuleNamespace(namespace) => {
                            rendered.push_str(&format!("<module {}>", namespace.path));
                        }
                        Value::Function(function) => {
                            rendered.push_str(&format!("<function {}>", function.name));
                        }
                        // `None` is the unit value; an absent optional renders by
                        // name in `print`, `str`, and interpolation like Python.
                        Value::Unit => rendered.push_str("None"),
                        Value::FfiHandle(handle) => {
                            rendered.push_str(&format!("<opaque {}>", handle.type_name()));
                        }
                        Value::Channel(_) => append_label(&mut rendered, "<queue>"),
                        Value::Task(_) => append_label(&mut rendered, "<task>"),
                        Value::TaskGroup(_) => append_label(&mut rendered, "<tasks>"),
                        Value::File(_) => append_label(&mut rendered, "<file>"),
                        Value::TcpListener(_) => append_label(&mut rendered, "<tcp-listener>"),
                        Value::TcpStream(_) => append_label(&mut rendered, "<tcp-stream>"),
                        Value::UdpSocket(_) => append_label(&mut rendered, "<udp-socket>"),
                        Value::UdpDatagram(datagram) => rendered.push_str(&format!(
                            "<udp-datagram {} {} bytes>",
                            datagram.address,
                            datagram.data.len()
                        )),
                        Value::HttpListener(_) => append_label(&mut rendered, "<http-listener>"),
                        Value::HttpExchange(_) => append_label(&mut rendered, "<http-exchange>"),
                        Value::HttpResponse(_) => append_label(&mut rendered, "<http-stream>"),
                        Value::Tensor(_) => append_label(&mut rendered, "<tensor-node>"),
                        Value::Sync(_) => append_label(&mut rendered, "<sync-handle>"),
                        Value::WebSocketListener(_) => {
                            append_label(&mut rendered, "<websocket-listener>")
                        }
                        Value::WebSocket(_) => append_label(&mut rendered, "<websocket>"),
                        Value::ProcessChild(_) => append_label(&mut rendered, "<process-child>"),
                        Value::ProcessPipe(_) => append_label(&mut rendered, "<process-pipe>"),
                        Value::ProcessCompleted(completed) => rendered.push_str(&format!(
                            "<process-completed {}>",
                            completed.status().render()
                        )),
                        Value::ProcessSupervisor(_) => {
                            append_label(&mut rendered, "<process-supervisor>")
                        }
                        Value::UnixListener(_) => append_label(&mut rendered, "<unix-listener>"),
                        Value::UnixStream(_) => append_label(&mut rendered, "<unix-stream>"),
                        Value::TlsListener(_) => append_label(&mut rendered, "<tls-listener>"),
                        Value::TlsStream(_) => append_label(&mut rendered, "<tls-stream>"),
                        Value::Instance(instance) => {
                            let class = nominal_runtime_base_name(&instance.class_name);
                            if sync_host::is_handle_class(class) {
                                append_label(&mut rendered, "<sync-handle>");
                                continue;
                            }
                            rendered.push_str(class);
                            rendered.push('(');
                            actions.push(RenderAction::Static(")"));
                            let fields = instance
                                .fields
                                .iter()
                                .filter(|(name, _)| *name != DIRECT_RUNTIME_TYPE_FIELD)
                                .collect::<Vec<_>>();
                            for (index, (name, value)) in fields.into_iter().enumerate().rev() {
                                // A field read out of a class's block renders
                                // as its map form renders it.
                                let float32 = slots.is_some_and(|slots| slots.field(class, name));
                                actions.push(field_action(value, float32));
                                actions.push(RenderAction::Static("="));
                                actions.push(RenderAction::Text(name));
                                if index > 0 {
                                    actions.push(RenderAction::Static(", "));
                                }
                            }
                        }
                        Value::TraitObject(object) => {
                            actions.push(typed(&object.value, &object.held));
                        }
                        Value::Union(union) => actions.push(match &*union.union_type {
                            Type::Union(members) => match members.members.get(union.member_index) {
                                Some(member) => typed(&union.payload, member),
                                None => RenderAction::Value(&union.payload),
                            },
                            _ => RenderAction::Value(&union.payload),
                        }),
                        Value::EnumVariant(variant) => {
                            let enum_name = nominal_runtime_base_name(&variant.enum_name);
                            rendered.push_str(enum_name);
                            rendered.push('.');
                            rendered.push_str(&variant.variant_name);
                            if let VariantPayloads::Json(node) = &variant.payloads {
                                // Rendered from the tape. Making the payload
                                // a list or dict value first would link the
                                // list and dict code into every program that
                                // prints, since `print` renders this way.
                                rendered.push('(');
                                actions.push(RenderAction::Static(")"));
                                match node.payload_parts() {
                                    crate::json_tape::JsonPayloadParts::Text(text) => {
                                        actions.push(RenderAction::Text(text));
                                    }
                                    crate::json_tape::JsonPayloadParts::Scalar(value) => {
                                        actions.push(RenderAction::Owned(value));
                                    }
                                    crate::json_tape::JsonPayloadParts::Elements(elements) => {
                                        actions.push(RenderAction::Static("]"));
                                        let elements = elements.collect::<Vec<_>>();
                                        for (index, element) in
                                            elements.into_iter().enumerate().rev()
                                        {
                                            actions.push(RenderAction::Owned(element));
                                            if index > 0 {
                                                actions.push(RenderAction::Static(", "));
                                            }
                                        }
                                        actions.push(RenderAction::Static("["));
                                    }
                                    crate::json_tape::JsonPayloadParts::Entries(entries) => {
                                        actions.push(RenderAction::Static("}"));
                                        let entries = entries.collect::<Vec<_>>();
                                        for (index, (key, value)) in
                                            entries.into_iter().enumerate().rev()
                                        {
                                            actions.push(RenderAction::Owned(value));
                                            actions.push(RenderAction::Static(": "));
                                            actions.push(RenderAction::Text(key));
                                            if index > 0 {
                                                actions.push(RenderAction::Static(", "));
                                            }
                                        }
                                        actions.push(RenderAction::Static("{"));
                                    }
                                }
                            } else if !variant.payloads.is_empty() {
                                rendered.push('(');
                                actions.push(RenderAction::Static(")"));
                                for index in (0..variant.payloads.len()).rev() {
                                    let Some(payload) = variant.payloads.stored(index) else {
                                        continue;
                                    };
                                    // A payload read out of a variant's block
                                    // renders as its value form renders it.
                                    let float32 = slots.is_some_and(|slots| {
                                        slots.payload(enum_name, &variant.variant_name, index)
                                    });
                                    actions.push(slot_action(payload, float32));
                                    if index > 0 {
                                        actions.push(RenderAction::Static(", "));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(rendered)
    }
}

/// The `float32` fields and payloads a program declares, by class and enum
/// name. A value keeps a `float32` widened to `float64`, and a class
/// instance or enum variant keeps no types, so rendering one asks this
/// record which of its numbers to spell with `float32` digits. Both
/// backends build it from the same MIR (`mir::float32_slots`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Float32Slots {
    /// Each `float32` field, as its class and field name, in order. A
    /// program declares few, so a lookup scans them.
    fields: Vec<(String, String)>,
    /// Each `float32` payload, as its enum, variant, and position, in
    /// order.
    payloads: Vec<(String, String, usize)>,
}

impl Float32Slots {
    /// Records that field `field` of class `class` is a `float32`.
    pub fn add_field(&mut self, class: &str, field: &str) {
        let slot = (class.to_string(), field.to_string());
        if let Err(at) = self.fields.binary_search(&slot) {
            self.fields.insert(at, slot);
        }
    }

    /// Records that payload `index` of variant `variant` of `enum_name` is a
    /// `float32`.
    pub fn add_payload(&mut self, enum_name: &str, variant: &str, index: usize) {
        let slot = (enum_name.to_string(), variant.to_string(), index);
        if let Err(at) = self.payloads.binary_search(&slot) {
            self.payloads.insert(at, slot);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.payloads.is_empty()
    }

    fn field(&self, class: &str, field: &str) -> bool {
        self.fields
            .iter()
            .any(|(owner, name)| owner == class && name == field)
    }

    fn payload(&self, enum_name: &str, variant: &str, index: usize) -> bool {
        self.payloads.iter().any(|(owner, name, position)| {
            *position == index && owner == enum_name && name == variant
        })
    }

    /// The record as text, one slot per line in sorted order: `f`, the
    /// class, and the field, or `p`, the enum, the variant, and the payload
    /// position, separated by tabs.
    pub fn encode(&self) -> String {
        let mut lines = Vec::new();
        for (class, field) in &self.fields {
            lines.push(format!("f\t{class}\t{field}"));
        }
        for (enum_name, variant, index) in &self.payloads {
            lines.push(format!("p\t{enum_name}\t{variant}\t{index}"));
        }
        lines.sort();
        lines.join("\n")
    }

    /// Reads back what [`Self::encode`] wrote, or `None` for any other text.
    pub fn decode(text: &str) -> Option<Self> {
        let mut slots = Self::default();
        for line in text.lines() {
            match line.split('\t').collect::<Vec<_>>().as_slice() {
                ["f", class, field] => slots.add_field(class, field),
                ["p", enum_name, variant, index] => {
                    slots.add_payload(enum_name, variant, index.parse().ok()?)
                }
                _ => return None,
            }
        }
        Some(slots)
    }
}

/// A rendering callback for nominal values with a `Display` implementation.
/// It receives the value's base nominal type name and the value, and returns
/// `None` when the type has no implementation.
pub type DisplayHook<'a> = dyn FnMut(&str, &Value) -> Option<Result<String>> + 'a;

pub fn render_float(value: f64) -> String {
    format!("{value:?}")
}

pub fn render_float32(value: f32) -> String {
    format!("{value:?}")
}

fn is_float32_type(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "float32" && args.is_empty())
}

pub const MAX_FORMAT_COMPONENT: usize = 1_000_000;
pub const MAX_STRING_BYTES: usize = 64 * 1024 * 1024;

fn append_string_with_limit(output: &mut String, text: &str, limit: usize) -> Result<()> {
    let required = output
        .len()
        .checked_add(text.len())
        .ok_or_else(|| Diagnostic::coded("AU4005", "string allocation size overflow"))?;
    crate::builtin_limit::check(required as u64)?;
    if required > limit {
        return Err(Diagnostic::coded(
            "AU4005",
            format!("string output exceeds the maintained {limit}-byte allocation limit"),
        ));
    }
    output
        .try_reserve(text.len())
        .map_err(|_| Diagnostic::coded("AU4005", "string allocation failed"))?;
    output.push_str(text);
    Ok(())
}

pub fn append_string_checked(output: &mut String, text: &str) -> Result<()> {
    append_string_with_limit(output, text, MAX_STRING_BYTES)
}

/// [`append_string_checked`] for the text of a `str` value.
pub fn append_text_checked(output: &mut Text, text: &str) -> Result<()> {
    append_text_checked_with(output, text, text.is_ascii())
}

/// Appends `text`, whose ASCII flag the caller already knows, as
/// [`append_text_checked`] does, growing the storage once.
pub fn append_text_checked_with(output: &mut Text, text: &str, ascii: bool) -> Result<()> {
    let required = output
        .len()
        .checked_add(text.len())
        .ok_or_else(|| Diagnostic::coded("AU4005", "string allocation size overflow"))?;
    crate::builtin_limit::check(required as u64)?;
    if required > MAX_STRING_BYTES {
        return Err(Diagnostic::coded(
            "AU4005",
            format!(
                "string output exceeds the maintained {MAX_STRING_BYTES}-byte allocation limit"
            ),
        ));
    }
    output
        .try_push_with(text, ascii)
        .map_err(|_| Diagnostic::coded("AU4005", "string allocation failed"))
}

pub fn concat_text_checked(mut left: Text, right: &str) -> Result<Text> {
    append_text_checked(&mut left, right)?;
    Ok(left)
}

/// `left + right` read in place, or the error for a result over the
/// string limit.
pub fn concat_texts_checked(left: &Text, right: &Text) -> Result<Text> {
    if left.len().saturating_add(right.len()) > MAX_STRING_BYTES {
        return concat_text_checked(left.clone(), right);
    }
    Ok(Text::concat(left, right))
}

pub fn concat_strings_checked(mut left: String, right: &str) -> Result<String> {
    append_string_checked(&mut left, right)?;
    Ok(left)
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FormatSpecErrorKind {
    Syntax,
    Type,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormatSpecError {
    pub kind: FormatSpecErrorKind,
    pub message: String,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FormatAlignment {
    Left,
    Center,
    Right,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FormatSign {
    Minus,
    Plus,
    Space,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedFormatSpec {
    pub fill: char,
    pub alignment: Option<FormatAlignment>,
    pub sign: Option<FormatSign>,
    pub width: Option<usize>,
    pub zero_pad: bool,
    pub grouping: bool,
    pub precision: Option<usize>,
    pub ty: Option<char>,
}

fn format_syntax_error(message: impl Into<String>) -> FormatSpecError {
    FormatSpecError {
        kind: FormatSpecErrorKind::Syntax,
        message: message.into(),
    }
}

fn format_type_error(message: impl Into<String>) -> FormatSpecError {
    FormatSpecError {
        kind: FormatSpecErrorKind::Type,
        message: message.into(),
    }
}

pub fn parse_format_spec(source: &str) -> std::result::Result<ParsedFormatSpec, FormatSpecError> {
    if source.contains(['{', '}']) {
        return Err(format_syntax_error(
            "format specifications cannot contain nested replacement fields",
        ));
    }
    let chars = source.chars().collect::<Vec<_>>();
    let mut index = 0usize;
    let mut fill = ' ';
    let mut alignment = None;
    let alignment_for = |ch| match ch {
        '<' => Some(FormatAlignment::Left),
        '^' => Some(FormatAlignment::Center),
        '>' => Some(FormatAlignment::Right),
        _ => None,
    };
    if let Some(&first) = chars.first() {
        if let Some(value) = alignment_for(first) {
            alignment = Some(value);
            index = 1;
        } else if let Some(&second) = chars.get(1) {
            if let Some(value) = alignment_for(second) {
                fill = first;
                alignment = Some(value);
                index = 2;
            }
        }
    }

    let sign = match chars.get(index).copied() {
        Some('+') => {
            index += 1;
            Some(FormatSign::Plus)
        }
        Some('-') => {
            index += 1;
            Some(FormatSign::Minus)
        }
        Some(' ') => {
            index += 1;
            Some(FormatSign::Space)
        }
        _ => None,
    };

    let width_start = index;
    while chars.get(index).is_some_and(char::is_ascii_digit) {
        index += 1;
    }
    let width = if index > width_start {
        let value = chars[width_start..index]
            .iter()
            .collect::<String>()
            .parse::<usize>()
            .map_err(|_| format_syntax_error("format width is not a valid decimal integer"))?;
        if value > MAX_FORMAT_COMPONENT {
            return Err(format_syntax_error(format!(
                "format width cannot exceed {MAX_FORMAT_COMPONENT}"
            )));
        }
        Some(value)
    } else {
        None
    };
    let zero_pad = index > width_start && chars[width_start] == '0';

    let grouping = chars.get(index) == Some(&',');
    if grouping {
        index += 1;
    }

    let precision = if chars.get(index) == Some(&'.') {
        index += 1;
        let start = index;
        while chars.get(index).is_some_and(char::is_ascii_digit) {
            index += 1;
        }
        if start == index {
            return Err(format_syntax_error(
                "format precision requires decimal digits after `.`",
            ));
        }
        let value = chars[start..index]
            .iter()
            .collect::<String>()
            .parse::<usize>()
            .map_err(|_| format_syntax_error("format precision is not a valid decimal integer"))?;
        if value > MAX_FORMAT_COMPONENT {
            return Err(format_syntax_error(format!(
                "format precision cannot exceed {MAX_FORMAT_COMPONENT}"
            )));
        }
        Some(value)
    } else {
        None
    };

    let ty = chars.get(index).copied();
    if let Some(ty) = ty {
        if !matches!(ty, 'd' | 'f' | 'e' | 'x' | 'X' | 'b' | 'o' | '%' | 's') {
            return Err(format_syntax_error(format!(
                "unsupported format type `{ty}`; supported codes are d, f, e, x, X, b, o, %, and s"
            )));
        }
        index += 1;
    }
    if index != chars.len() {
        return Err(format_syntax_error(format!(
            "malformed format specification `{source}`"
        )));
    }
    Ok(ParsedFormatSpec {
        fill,
        alignment,
        sign,
        width,
        zero_pad,
        grouping,
        precision,
        ty,
    })
}

fn format_type_family(ty: &Type) -> (&'static str, bool, bool, bool) {
    match ty {
        Type::Named(name, args) if args.is_empty() && name == "str" => ("str", true, false, false),
        Type::Named(name, args)
            if args.is_empty() && IntegerKind::from_runtime_type_name(name).is_some() =>
        {
            ("integer", false, true, true)
        }
        Type::Named(name, args)
            if args.is_empty() && matches!(name.as_str(), "float32" | "float64") =>
        {
            ("float", false, false, true)
        }
        _ => ("value", false, false, false),
    }
}

pub fn validate_format_spec_for_type(
    spec: &ParsedFormatSpec,
    value_type: &Type,
) -> std::result::Result<(), FormatSpecError> {
    let (family, is_string, is_integer, is_numeric) = format_type_family(value_type);
    match spec.ty {
        Some('s') if !is_string => {
            return Err(format_type_error(format!(
                "format code `s` requires `str`, found {family}"
            )))
        }
        Some('d' | 'x' | 'X' | 'b' | 'o') if !is_integer => {
            return Err(format_type_error(format!(
                "integer format code requires an integer value, found {family}"
            )))
        }
        Some('f' | 'e' | '%') if !is_numeric => {
            return Err(format_type_error(format!(
                "numeric format code requires an integer or floating value, found {family}"
            )))
        }
        Some(_) | None => {}
    }
    if spec.sign.is_some() && !is_numeric {
        return Err(format_type_error(
            "a format sign is valid only for numeric values",
        ));
    }
    if spec.zero_pad && !is_numeric {
        return Err(format_type_error(
            "zero-padding shorthand is valid only for numeric values",
        ));
    }
    if spec.grouping && !matches!(spec.ty, Some('d' | 'f' | '%')) {
        return Err(format_type_error(
            "the thousands separator is valid only with d, f, and %",
        ));
    }
    if spec.precision.is_some() && !matches!(spec.ty, Some('s' | 'f' | 'e' | '%')) {
        return Err(format_type_error(
            "precision requires s, f, e, or %; integer precision is available only through f, e, and %",
        ));
    }
    Ok(())
}

fn group_decimal_digits(value: &str) -> String {
    let (head, tail) = value.split_once('.').unwrap_or((value, ""));
    let mut grouped = String::with_capacity(value.len() + value.len() / 3);
    let first = head.len() % 3;
    let mut index = 0usize;
    if first != 0 {
        grouped.push_str(&head[..first]);
        index = first;
    }
    while index < head.len() {
        if !grouped.is_empty() {
            grouped.push(',');
        }
        grouped.push_str(&head[index..index + 3]);
        index += 3;
    }
    if !tail.is_empty() {
        grouped.push('.');
        grouped.push_str(tail);
    }
    grouped
}

fn normalize_scientific_exponent(rendered: String) -> String {
    let Some((mantissa, exponent)) = rendered.split_once('e') else {
        return rendered;
    };
    let parsed = exponent.parse::<i32>().unwrap_or(0);
    format!("{mantissa}e{parsed:+03}")
}

fn integer_magnitude(value: IntegerValue, radix: u32, uppercase: bool) -> (bool, String) {
    let (negative, magnitude) = match value.representation() {
        crate::integer::IntegerRepresentation::Signed(value) if value < 0 => {
            (true, value.unsigned_abs())
        }
        crate::integer::IntegerRepresentation::Signed(value) => (false, value as u128),
        crate::integer::IntegerRepresentation::Unsigned(value) => (false, value),
    };
    let rendered = match (radix, uppercase) {
        (2, _) => format!("{magnitude:b}"),
        (8, _) => format!("{magnitude:o}"),
        (16, false) => format!("{magnitude:x}"),
        (16, true) => format!("{magnitude:X}"),
        _ => magnitude.to_string(),
    };
    (negative, rendered)
}

fn apply_numeric_sign(mut magnitude: String, negative: bool, sign: Option<FormatSign>) -> String {
    let prefix = if negative {
        Some('-')
    } else {
        match sign {
            Some(FormatSign::Plus) => Some('+'),
            Some(FormatSign::Space) => Some(' '),
            Some(FormatSign::Minus) | None => None,
        }
    };
    if let Some(prefix) = prefix {
        magnitude.insert(0, prefix);
    }
    magnitude
}

fn apply_format_width(rendered: String, spec: &ParsedFormatSpec, numeric: bool) -> Result<String> {
    let width = spec.width.unwrap_or(0);
    let length = rendered.chars().count();
    if length >= width {
        if rendered.len() > MAX_STRING_BYTES {
            return Err(Diagnostic::coded(
                "AU4005",
                format!(
                    "string output exceeds the maintained {MAX_STRING_BYTES}-byte allocation limit"
                ),
            ));
        }
        return Ok(rendered);
    }
    let padding = width - length;
    if spec.zero_pad && spec.alignment.is_none() && numeric {
        let Some(padding_bytes) = padding.checked_add(rendered.len()) else {
            return Err(Diagnostic::coded(
                "AU4005",
                "string allocation size overflow",
            ));
        };
        if padding_bytes > MAX_STRING_BYTES {
            return Err(Diagnostic::coded(
                "AU4005",
                format!(
                    "string output exceeds the maintained {MAX_STRING_BYTES}-byte allocation limit"
                ),
            ));
        }
        let mut output = String::new();
        if output.try_reserve_exact(padding_bytes).is_err() {
            return Err(Diagnostic::coded("AU4005", "string allocation failed"));
        }
        let sign_bytes = rendered
            .chars()
            .next()
            .filter(|prefix| matches!(prefix, '+' | '-' | ' '))
            .map_or(0, char::len_utf8);
        output.push_str(&rendered[..sign_bytes]);
        output.extend(std::iter::repeat_n('0', padding));
        output.push_str(&rendered[sign_bytes..]);
        return Ok(output);
    }
    let alignment = spec.alignment.unwrap_or(if numeric {
        FormatAlignment::Right
    } else {
        FormatAlignment::Left
    });
    let (left, right) = match alignment {
        FormatAlignment::Left => (0, padding),
        FormatAlignment::Right => (padding, 0),
        FormatAlignment::Center => (padding / 2, padding - padding / 2),
    };
    let fill = if spec.zero_pad { '0' } else { spec.fill };
    let padding_bytes = padding
        .checked_mul(fill.len_utf8())
        .and_then(|bytes| bytes.checked_add(rendered.len()))
        .ok_or_else(|| Diagnostic::coded("AU4005", "string allocation size overflow"))?;
    if padding_bytes > MAX_STRING_BYTES {
        return Err(Diagnostic::coded(
            "AU4005",
            format!(
                "string output exceeds the maintained {MAX_STRING_BYTES}-byte allocation limit"
            ),
        ));
    }
    let mut output = String::new();
    output
        .try_reserve_exact(padding_bytes)
        .map_err(|_| Diagnostic::coded("AU4005", "string allocation failed"))?;
    output.extend(std::iter::repeat_n(fill, left));
    output.push_str(&rendered);
    output.extend(std::iter::repeat_n(fill, right));
    Ok(output)
}

#[cfg(test)]
pub fn format_runtime_value(value: &Value, value_type: &Type, source: &str) -> Result<String> {
    format_runtime_value_with(value, value_type, source, &mut |value| Ok(value.render()))
}

/// Formats a value with an explicit specification, rendering a value with
/// no numeric or text code through `render`.
pub fn format_runtime_value_with(
    value: &Value,
    value_type: &Type,
    source: &str,
    render: &mut dyn FnMut(&Value) -> Result<String>,
) -> Result<String> {
    let spec = parse_format_spec(source).map_err(|error| {
        Diagnostic::coded(
            match error.kind {
                FormatSpecErrorKind::Syntax => "AU1101",
                FormatSpecErrorKind::Type => "AU2002",
            },
            error.message,
        )
    })?;
    validate_format_spec_for_type(&spec, value_type)
        .map_err(|error| Diagnostic::coded("AU2002", error.message))?;
    let (family, _is_string, is_integer, is_numeric) = format_type_family(value_type);
    let runtime_matches_static_family = match family {
        "str" => matches!(value, Value::String(_)),
        "integer" => matches!(value, Value::Int(_)),
        "float" => matches!(value, Value::Float(_)),
        _ => true,
    };
    if !runtime_matches_static_family {
        return Err(Diagnostic::coded(
            "AU4001",
            format!(
                "internal format contract mismatch: runtime value does not match static {family} type"
            ),
        ));
    }

    let rendered = match (spec.ty, value) {
        (Some('s'), Value::String(text)) => {
            if spec.precision.is_none() && text.len() > MAX_STRING_BYTES {
                return Err(Diagnostic::coded(
                    "AU4005",
                    format!(
                        "string output exceeds the maintained {MAX_STRING_BYTES}-byte allocation limit"
                    ),
                ));
            }
            text.chars()
                .take(spec.precision.unwrap_or(usize::MAX))
                .collect::<String>()
        }
        (Some(code @ ('d' | 'x' | 'X' | 'b' | 'o')), Value::Int(integer)) => {
            let radix = match code {
                'x' | 'X' => 16,
                'b' => 2,
                'o' => 8,
                _ => 10,
            };
            let (negative, mut magnitude) = integer_magnitude(*integer, radix, code == 'X');
            if spec.grouping {
                magnitude = group_decimal_digits(&magnitude);
            }
            apply_numeric_sign(magnitude, negative, spec.sign)
        }
        (Some(code @ ('f' | 'e' | '%')), Value::Int(integer)) => {
            format_numeric_integer(*integer, code, &spec)
        }
        (Some(code @ ('f' | 'e' | '%')), Value::Float(number)) => {
            let mut number = if is_float32_type(value_type) {
                *number as f32 as f64
            } else {
                *number
            };
            if code == '%' {
                number *= 100.0;
            }
            format_numeric_float(number, code, &spec)
        }
        (None, Value::Float(number)) => {
            let rendered = if is_float32_type(value_type) {
                render_float32(*number as f32)
            } else {
                render_float(*number)
            };
            // A NaN renders without a sign, as `print` writes it.
            apply_numeric_sign(
                rendered.trim_start_matches('-').to_string(),
                number.is_sign_negative() && !number.is_nan(),
                spec.sign,
            )
        }
        (None, Value::Int(integer)) => {
            let (negative, magnitude) = integer_magnitude(*integer, 10, false);
            apply_numeric_sign(magnitude, negative, spec.sign)
        }
        (None, _) => render(value)?,
        (Some(code), _) => {
            unreachable!("format code `{code}` was validated against the runtime value family")
        }
    };
    apply_format_width(rendered, &spec, is_numeric || is_integer)
}

fn decimal_round_significant(mut digits: String, significant: usize) -> (String, bool) {
    if digits.len() <= significant {
        digits.extend(std::iter::repeat_n('0', significant - digits.len()));
        return (digits, false);
    }
    let discarded = digits.as_bytes()[significant..].to_vec();
    digits.truncate(significant);
    let round_up = discarded[0] > b'5'
        || (discarded[0] == b'5'
            && (discarded[1..].iter().any(|digit| *digit != b'0')
                || digits
                    .as_bytes()
                    .last()
                    .is_some_and(|digit| (digit - b'0') % 2 == 1)));
    if !round_up {
        return (digits, false);
    }
    let mut bytes = digits.into_bytes();
    for digit in bytes.iter_mut().rev() {
        if *digit != b'9' {
            *digit += 1;
            return (
                String::from_utf8(bytes).expect("decimal digits are UTF-8"),
                false,
            );
        }
        *digit = b'0';
    }
    bytes[0] = b'1';
    (
        String::from_utf8(bytes).expect("decimal digits are UTF-8"),
        true,
    )
}

fn format_numeric_integer(integer: IntegerValue, code: char, spec: &ParsedFormatSpec) -> String {
    let (negative, mut digits) = integer_magnitude(integer, 10, false);
    let precision = spec.precision.unwrap_or(6);
    let mut rendered = if code == 'e' {
        if digits == "0" {
            let fraction = "0".repeat(precision);
            if precision == 0 {
                "0e+00".to_string()
            } else {
                format!("0.{fraction}e+00")
            }
        } else {
            let mut exponent = digits.len() - 1;
            let (rounded, carried) = decimal_round_significant(digits, precision + 1);
            if carried {
                exponent += 1;
            }
            let (first, rest) = rounded.split_at(1);
            if precision == 0 {
                format!("{first}e{exponent:+03}")
            } else {
                format!("{first}.{rest}e{exponent:+03}")
            }
        }
    } else {
        if code == '%' {
            digits.push_str("00");
        }
        if spec.grouping {
            digits = group_decimal_digits(&digits);
        }
        if precision == 0 {
            digits
        } else {
            format!("{digits}.{}", "0".repeat(precision))
        }
    };
    rendered = apply_numeric_sign(rendered, negative, spec.sign);
    if code == '%' {
        rendered.push('%');
    }
    rendered
}

/// The most places Rust's formatter writes; it panics past them.
const MAX_FORMATTER_PRECISION: usize = u16::MAX as usize;

/// `magnitude` with `precision` places, in scientific form with
/// `scientific`. A finite `float64` has at most 1074 places after the
/// point and 767 significant digits, so the places past the formatter's
/// limit are all zeros and are appended as zeros.
fn fixed_precision_float(magnitude: f64, precision: usize, scientific: bool) -> String {
    // Scientific form writes one digit more than its places.
    let written = precision.min(MAX_FORMATTER_PRECISION - usize::from(scientific));
    let mut rendered = if scientific {
        format!("{magnitude:.written$e}")
    } else {
        format!("{magnitude:.written$}")
    };
    let zeros = precision - written;
    if zeros > 0 {
        let at = if scientific {
            rendered.find('e').unwrap_or(rendered.len())
        } else {
            rendered.len()
        };
        rendered.insert_str(at, &"0".repeat(zeros));
    }
    rendered
}

fn format_numeric_float(number: f64, code: char, spec: &ParsedFormatSpec) -> String {
    let negative = number.is_sign_negative();
    let magnitude = number.abs();
    let precision = spec.precision.unwrap_or(6);
    let mut rendered = if magnitude.is_nan() {
        "nan".to_string()
    } else if magnitude.is_infinite() {
        "inf".to_string()
    } else if code == 'e' {
        normalize_scientific_exponent(fixed_precision_float(magnitude, precision, true))
    } else {
        fixed_precision_float(magnitude, precision, false)
    };
    if spec.grouping && magnitude.is_finite() {
        rendered = group_decimal_digits(&rendered);
    }
    rendered = apply_numeric_sign(rendered, negative, spec.sign);
    if code == '%' {
        rendered.push('%');
    }
    rendered
}

/// Python's float `divmod`, except that a zero divisor follows IEEE 754:
/// the quotient is `left / right`, an infinity or NaN, and the remainder is
/// NaN.
pub fn float_floor_divmod(left: f64, right: f64) -> (f64, f64) {
    if right == 0.0 {
        return (left / right, f64::NAN);
    }
    let mut remainder = left % right;
    let mut quotient = (left - remainder) / right;

    if remainder != 0.0 {
        if remainder.is_sign_negative() != right.is_sign_negative() {
            remainder += right;
            quotient -= 1.0;
        }
    } else {
        remainder = 0.0_f64.copysign(right);
    }

    let quotient = if quotient != 0.0 {
        let mut floored = quotient.floor();
        if quotient - floored > 0.5 {
            floored += 1.0;
        }
        floored
    } else {
        0.0_f64.copysign(left / right)
    };

    (quotient, remainder)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatPowerWidth {
    Float32,
    Float64,
}

/// Implements the shared floating-power contract at the destination type's
/// width. Computing float32 power in f64 and narrowing afterwards can both
/// double-round finite results and hide destination-width overflow.
pub fn float_power(left: f64, right: f64, width: FloatPowerWidth) -> Result<f64> {
    if right == 0.0 || left == 1.0 {
        return Ok(1.0);
    }
    if left.is_nan() || right.is_nan() {
        return Ok(f64::NAN);
    }
    if left == 0.0 && right.is_finite() && right < 0.0 {
        return Err(Diagnostic::coded("AU4001", "floating power domain error"));
    }
    if left.is_finite() && left < 0.0 && right.is_finite() && right != right.trunc() {
        return Err(Diagnostic::coded("AU4001", "floating power domain error"));
    }

    let result = match width {
        FloatPowerWidth::Float32 => libm::powf(left as f32, right as f32) as f64,
        FloatPowerWidth::Float64 => libm::pow(left, right),
    };
    if left.is_finite() && right.is_finite() && result.is_infinite() {
        return Err(Diagnostic::coded("AU4002", "floating power overflow"));
    }
    if result.is_nan() {
        return Err(Diagnostic::coded("AU4001", "floating power domain error"));
    }
    Ok(result)
}

/// `round(value)` of a float: ties go to the even neighbour, and the result
/// must fit the complete mathematical `int64` range.
pub fn round_float_to_int64(value: f64) -> Result<i64> {
    let rounded = value.round_ties_even();
    const I64_MIN_AS_F64: f64 = -9_223_372_036_854_775_808.0;
    const I64_MAX_EXCLUSIVE_AS_F64: f64 = 9_223_372_036_854_775_808.0;
    if !rounded.is_finite() || !(I64_MIN_AS_F64..I64_MAX_EXCLUSIVE_AS_F64).contains(&rounded) {
        return Err(Diagnostic::coded(
            "AU4002",
            format!(
                "`round(...)` cannot represent `{}` as `int64`",
                render_float(value)
            ),
        ));
    }
    Ok(rounded as i64)
}

/// Implements Aura's exact `round(value)` numeric contract for both
/// execution backends. Floating results use ties-to-even and must fit the
/// complete mathematical `int64` range; integer values retain their exact
/// runtime kind.
pub fn round_numeric_value(value: &Value) -> Result<Value> {
    match value {
        Value::Int(value) => Ok(Value::Int(*value)),
        Value::Float(value) => {
            round_float_to_int64(*value).map(|rounded| Value::Int(IntegerValue::from_i64(rounded)))
        }
        other => Err(Diagnostic::coded(
            "AU4001",
            format!(
                "`round(...)` expects an integer, `float32`, or `float64`, found `{}`",
                other.render()
            ),
        )),
    }
}

/// Implements Aura's paired floor quotient/remainder contract once so MIR
/// and direct execution cannot drift. `operand_type` is the statically
/// checked exact type used for both tuple elements.
pub fn divmod_numeric_values(left: &Value, right: &Value, operand_type: &Type) -> Result<Value> {
    let integer_kind = match operand_type {
        Type::Named(name, args) if args.is_empty() => IntegerKind::from_runtime_type_name(name),
        _ => None,
    };
    let (quotient, remainder) = match (left, right) {
        (Value::Int(_), Value::Int(right)) if right.is_zero() => {
            return Err(Diagnostic::coded(
                "AU4004",
                "`divmod(...)` divisor cannot be zero",
            ))
        }
        (Value::Int(left), Value::Int(right)) => {
            let mut quotient = left.checked_floor_div(*right).ok_or_else(|| {
                Diagnostic::coded("AU4002", "`divmod(...)` integer quotient overflow")
            })?;
            let mut remainder = left.checked_floor_rem(*right).ok_or_else(|| {
                Diagnostic::coded("AU4002", "`divmod(...)` integer remainder overflow")
            })?;
            if let Some(kind) = integer_kind {
                quotient = quotient.with_runtime_kind(kind).ok_or_else(|| {
                    Diagnostic::coded("AU4002", "`divmod(...)` integer quotient overflow")
                })?;
                remainder = remainder.with_runtime_kind(kind).ok_or_else(|| {
                    Diagnostic::coded("AU4002", "`divmod(...)` integer remainder overflow")
                })?;
            }
            (Value::Int(quotient), Value::Int(remainder))
        }
        (Value::Float(left), Value::Float(right)) => {
            let (quotient, remainder) = float_floor_divmod(*left, *right);
            (Value::Float(quotient), Value::Float(remainder))
        }
        _ => {
            return Err(Diagnostic::coded(
                "AU4001",
                format!(
                "`divmod(...)` expects two values of one exact numeric type, found `{}` and `{}`",
                left.render(),
                right.render()
            ),
            ))
        }
    };
    Ok(Value::Tuple(TupleValue {
        element_types: vec![operand_type.clone(), operand_type.clone()].into(),
        elements: vec![quotient, remainder],
    }))
}

impl ChannelValue {
    fn has_pending_values(&self) -> bool {
        !lock_mutex(&self.inner.state).queue.is_empty()
    }

    /// Brings the lock-free `fill` up to date with the locked `state`.
    fn note_fill(&self, state: &ChannelInner) {
        let closed = if state.closed { CHANNEL_CLOSED } else { 0 };
        self.inner
            .fill
            .store(state.queue.len() | closed, Ordering::Release);
    }

    /// Whether a receive may find a value or the end, by the hint.
    fn may_receive(&self) -> bool {
        self.inner.fill.load(Ordering::Acquire) != 0
    }

    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::with_optional_capacity(None)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_optional_capacity(Some(capacity))
    }

    /// A channel a pool thread completes. The task-group deadlock probe
    /// counts a task waiting on one as able to make progress.
    fn host_completion() -> Self {
        Self::with_options(None, true)
    }

    fn with_optional_capacity(capacity: Option<usize>) -> Self {
        Self::with_options(capacity, false)
    }

    fn with_options(capacity: Option<usize>, host_completion: bool) -> Self {
        Self {
            inner: Arc::new(ChannelState {
                state: Mutex::new(ChannelInner {
                    queue: QueueItems::new(),
                    closed: false,
                    capacity,
                }),
                fill: AtomicUsize::new(0),
                producer_tasks: Mutex::new(WeakTaskRegistry::new()),
                task_handles: Mutex::new(WeakTaskRegistry::new()),
                sender_tasks: Mutex::new(WeakTaskRegistry::new()),
                receiver_tasks: Mutex::new(WeakTaskRegistry::new()),
                last_receiver: AtomicU64::new(u64::MAX),
                receiver_streak: AtomicU32::new(0),
                recv_waits: AtomicUsize::new(0),
                recv_reactor_subscribers: Mutex::new(IdHashMap::default()),
                send_reactor_subscribers: Mutex::new(IdHashMap::default()),
                runtime_type_name: HeldTypeName::default(),
                host_completion,
            }),
        }
    }

    pub fn runtime_type_name(&self) -> Option<String> {
        self.inner.runtime_type_name.get()
    }

    pub fn set_runtime_type_name(&self, runtime_type_name: &RuntimeName) {
        self.inner.runtime_type_name.set(runtime_type_name);
    }

    /// Whether the last name set was `name` itself. Takes no lock.
    pub(crate) fn is_named(&self, name: &RuntimeName) -> bool {
        self.inner.runtime_type_name.is(name)
    }
}

/// Appends the text of an `int`, `float`, or `bool` value and returns true,
/// or returns false for any other value.
fn render_scalar(value: &Value, rendered: &mut String) -> bool {
    match value {
        Value::Int(value) => rendered.push_str(&value.to_string()),
        Value::Float(value) => rendered.push_str(&render_float(*value)),
        Value::Bool(value) => rendered.push_str(if *value { "true" } else { "false" }),
        _ => return false,
    }
    true
}

pub fn collect_queue_values(value: &Value, queues: &mut Vec<ChannelValue>) {
    match value {
        Value::Union(union) => collect_queue_values(&union.payload, queues),
        Value::Channel(channel) => queues.push(channel.clone()),
        Value::Tuple(tuple) => {
            for element in &tuple.elements {
                collect_queue_values(element, queues);
            }
        }
        Value::Vec(vector) => {
            for element in vector.elements.value_refs().unwrap_or_default() {
                collect_queue_values(element, queues);
            }
        }
        Value::Set(set) => {
            for element in &set.elements {
                collect_queue_values(element, queues);
            }
        }
        Value::Map(map) => {
            for (key, value) in &map.entries {
                collect_queue_values(key, queues);
                collect_queue_values(value, queues);
            }
        }
        Value::Instance(instance) => {
            for value in instance.fields.values() {
                collect_queue_values(&value, queues);
            }
        }
        Value::EnumVariant(variant) => {
            for payload in variant.payloads.iter() {
                collect_queue_values(&payload, queues);
            }
        }
        _ => {}
    }
}

fn register_current_task_queue_handles(value: &Value) {
    // A scalar or a `str` holds no queue, so the task is not looked up.
    if matches!(
        value,
        Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::String(_) | Value::Unit
    ) {
        return;
    }
    // Nor does an instance whose class has no field that could hold one.
    if let Value::Instance(instance) = value {
        let typed = instance.fields.typed();
        if typed.is_some_and(|fields| !fields.layout().may_hold_queue()) {
            return;
        }
    }
    let mut queues = Vec::new();
    collect_queue_values(value, &mut queues);
    if queues.is_empty() {
        return;
    }
    let Some(task) = current_lightweight_task() else {
        return;
    };
    for queue in queues {
        queue.register_task_handle(&task);
    }
}

#[cfg(test)]
pub fn register_task_as_queue_producer_for_values<'a>(
    values: impl IntoIterator<Item = &'a Value>,
    task: &TaskValue,
) {
    let mut queues = Vec::new();
    for value in values {
        collect_queue_values(value, &mut queues);
    }
    for queue in queues {
        queue.register_producer_task(task);
        queue.register_task_handle(task);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TryRecvResult {
    Value(Value),
    Closed,
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TrySendResult {
    Sent,
    Closed(Value),
    Full(Value),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SendValueError {
    Closed(Box<Value>),
    Cancelled(Box<Value>),
    TimedOut(Box<Value>),
    Full(Box<Value>),
}

impl SendValueError {
    fn into_value(self) -> Box<Value> {
        match self {
            Self::Closed(value)
            | Self::Cancelled(value)
            | Self::TimedOut(value)
            | Self::Full(value) => value,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecvValueResult {
    Value(Value),
    Closed,
    TimedOut,
    Cancelled,
}

#[derive(Clone, Debug)]
pub enum TaskWaitStatus {
    Ready(std::result::Result<Value, Diagnostic>),
    TimedOut,
    Cancelled,
}

impl ChannelValue {
    fn register_task(tasks: &Mutex<WeakTaskRegistry>, task: &TaskValue) {
        let mut registry = lock_mutex(tasks);
        let identity = Arc::as_ptr(&task.inner) as usize;
        registry.tasks.insert(identity, Arc::downgrade(&task.inner));
        if registry.tasks.len() >= registry.next_prune_at {
            registry.tasks.retain(|_, task| task.strong_count() > 0);
            registry.next_prune_at = registry.tasks.len().saturating_mul(2).max(256);
        }
    }

    fn registered_tasks(tasks: &Mutex<WeakTaskRegistry>) -> Vec<TaskValue> {
        let mut registry = lock_mutex(tasks);
        let mut live = Vec::new();
        registry.tasks.retain(|_, task| {
            if let Some(inner) = task.upgrade() {
                live.push(TaskValue { inner });
                true
            } else {
                false
            }
        });
        registry.next_prune_at = registry.tasks.len().saturating_mul(2).max(256);
        live
    }

    fn register_current_sender(&self) {
        self.register_current_task(&self.inner.sender_tasks, true);
    }

    fn register_current_receiver(&self) {
        self.register_current_task(&self.inner.receiver_tasks, false);
    }

    /// Registers the running task in `tasks` unless it already did so for
    /// this queue and role.
    fn register_current_task(&self, tasks: &Mutex<WeakTaskRegistry>, sender: bool) {
        // Nearly every call finds the queue and role in the task's memo,
        // which is read where the context lies: the look runs no code that
        // could reach the context again.
        let queue = Arc::as_ptr(&self.inner);
        let known = CURRENT_LIGHTWEIGHT_TASK_CONTEXT.with(|slot| {
            slot.borrow().as_ref().is_some_and(|context| {
                context
                    .registered_queue_roles
                    .borrow()
                    .iter()
                    .any(|(known, role)| *role == sender && std::ptr::eq(known.as_ptr(), queue))
            })
        });
        if known {
            return;
        }
        let task = with_current_lightweight_task_context(|context| {
            let mut roles = context.registered_queue_roles.borrow_mut();
            let queue = Arc::as_ptr(&self.inner);
            if roles
                .iter()
                .any(|(known, role)| *role == sender && std::ptr::eq(known.as_ptr(), queue))
            {
                return None;
            }
            let task = context.task_state.upgrade()?;
            if roles.len() < REGISTERED_QUEUE_ROLE_MEMO {
                roles.push((Arc::downgrade(&self.inner), sender));
            }
            Some(TaskValue { inner: task })
        })
        .flatten();
        if let Some(task) = task {
            Self::register_task(tasks, &task);
        }
    }

    /// Notes a receive by the running task and returns how many receives
    /// in a row before it the same task made from this queue.
    fn note_receiver(&self) -> u32 {
        let task = current_lightweight_task_id().unwrap_or(u64::MAX);
        if self.inner.last_receiver.swap(task, Ordering::Relaxed) == task {
            self.inner
                .receiver_streak
                .fetch_add(1, Ordering::Relaxed)
                .saturating_add(1)
        } else {
            self.inner.receiver_streak.store(0, Ordering::Relaxed);
            0
        }
    }

    fn subscribe_reactor_recv(&self, subscription: &ReactorSubscription, ignore_closed: bool) {
        let mut waits = lock_mutex(&self.inner.recv_reactor_subscribers);
        waits
            .entry(subscription.identity())
            .or_insert_with(|| ReactorRecvSubscription {
                target: subscription.clone(),
                ignore_closed,
            });
        self.inner.recv_waits.store(waits.len(), Ordering::SeqCst);
    }

    fn unsubscribe_reactor_recv(&self, subscription: &ReactorSubscription) {
        // A wake takes its waits out of the map, so a woken wait finds none.
        if self.inner.recv_waits.load(Ordering::SeqCst) == 0 {
            return;
        }
        let mut waits = lock_mutex(&self.inner.recv_reactor_subscribers);
        waits.remove(&subscription.identity());
        self.inner.recv_waits.store(waits.len(), Ordering::SeqCst);
    }

    fn subscribe_reactor_send(&self, subscription: &ReactorSubscription) {
        subscribe_reactor_target(&self.inner.send_reactor_subscribers, subscription);
    }

    fn unsubscribe_reactor_send(&self, subscription: &ReactorSubscription) {
        unsubscribe_reactor_target(&self.inner.send_reactor_subscribers, subscription);
    }

    fn wake_reactor_receivers_for_value(&self) {
        if self.inner.recv_waits.load(Ordering::SeqCst) == 0 {
            return;
        }
        let targets = {
            let mut waits = lock_mutex(&self.inner.recv_reactor_subscribers);
            self.inner.recv_waits.store(0, Ordering::SeqCst);
            std::mem::take(&mut *waits)
        };
        let mut targets: Vec<_> = targets.into_values().collect();
        targets.sort_unstable_by_key(|target| target.target.identity());
        for target in targets {
            let _ = target.target.wake();
        }
    }

    fn wake_closed_reactor_receivers(&self) {
        let targets = {
            let mut subscribers = lock_mutex(&self.inner.recv_reactor_subscribers);
            let mut targets = Vec::new();
            subscribers.retain(|_, entry| {
                if entry.ignore_closed {
                    true
                } else {
                    targets.push(entry.target.clone());
                    false
                }
            });
            self.inner
                .recv_waits
                .store(subscribers.len(), Ordering::SeqCst);
            targets
        };
        let mut targets = targets;
        targets.sort_unstable_by_key(ReactorSubscription::identity);
        for target in targets {
            let _ = target.wake();
        }
    }

    fn is_ready_for_scheduler_recv(&self, ignore_closed: bool) -> bool {
        let state = lock_mutex(&self.inner.state);
        !state.queue.is_empty() || (!ignore_closed && state.closed)
    }

    pub fn is_ready_for_scheduler_send(&self) -> bool {
        let state = lock_mutex(&self.inner.state);
        state.closed
            || state
                .capacity
                .is_none_or(|capacity| state.queue.len() < capacity)
    }

    pub fn register_task_handle(&self, task: &TaskValue) {
        Self::register_task(&self.inner.task_handles, task);
    }

    pub fn register_producer_task(&self, task: &TaskValue) {
        Self::register_task(&self.inner.producer_tasks, task);
    }

    fn registered_producer_tasks(&self) -> Vec<TaskValue> {
        Self::registered_tasks(&self.inner.producer_tasks)
    }

    fn registered_task_handles(&self) -> Vec<TaskValue> {
        Self::registered_tasks(&self.inner.task_handles)
    }

    fn registered_sender_tasks(&self) -> Vec<TaskValue> {
        Self::registered_tasks(&self.inner.sender_tasks)
    }

    fn registered_receiver_tasks(&self) -> Vec<TaskValue> {
        Self::registered_tasks(&self.inner.receiver_tasks)
    }

    fn is_open(&self) -> bool {
        !lock_mutex(&self.inner.state).closed
    }

    #[cfg(test)]
    fn all_registered_producer_tasks_completed(&self) -> bool {
        self.registered_producer_tasks()
            .iter()
            .all(TaskValue::is_completed)
    }

    /// A receive that finds a value now, and whether the caller then yields
    /// to the other tasks. `None` leaves the whole receive to the caller: no
    /// value was there, or the queue is closed.
    pub fn receive_now(&self) -> Option<(Value, bool)> {
        self.take_now(QueueItems::pop_front)
    }

    /// [`Self::receive_now`] for an item of `layout`: the item's words, when
    /// the queue keeps them, are written at `dst`, and `None` is returned in
    /// place of its value.
    ///
    /// # Safety
    ///
    /// `dst` is valid for writes of `layout.stride_words()` words.
    pub unsafe fn receive_plain_now(
        &self,
        layout: &'static PlainLayout,
        dst: *mut u64,
    ) -> Option<(Option<Value>, bool)> {
        // SAFETY: the caller's contract.
        self.take_now(|items| match unsafe { items.pop_plain(layout, dst) } {
            PoppedPlain::Empty => None,
            PoppedPlain::Written => Some(None),
            PoppedPlain::Value(value) => Some(Some(value)),
        })
    }

    fn take_now<T: ReceivedItem>(
        &self,
        take: impl FnOnce(&mut QueueItems) -> Option<T>,
    ) -> Option<(T, bool)> {
        if !self.may_receive() {
            return None;
        }
        match self.try_take(take) {
            Taken::Item(item) => {
                let yields = self.inner.fill.load(Ordering::Acquire) & !CHANNEL_CLOSED != 0
                    && receive_yield_is_due(self);
                Some((item, yields))
            }
            Taken::Closed | Taken::Empty => None,
        }
    }

    pub fn try_recv(&self) -> TryRecvResult {
        match self.try_take(QueueItems::pop_front) {
            Taken::Item(value) => TryRecvResult::Value(value),
            Taken::Closed => TryRecvResult::Closed,
            Taken::Empty => TryRecvResult::Empty,
        }
    }

    fn try_take<T: ReceivedItem>(
        &self,
        take: impl FnOnce(&mut QueueItems) -> Option<T>,
    ) -> Taken<T> {
        self.register_current_receiver();
        let mut state = lock_mutex(&self.inner.state);
        let was_full = state
            .capacity
            .is_some_and(|capacity| state.queue.len() >= capacity);
        if let Some(item) = take(&mut state.queue) {
            self.note_fill(&state);
            drop(state);
            if let Some(value) = item.value() {
                register_current_task_queue_handles(value);
            }
            if was_full {
                wake_reactor_subscribers(&self.inner.send_reactor_subscribers);
            }
            notify_runtime_scheduler_if_started();
            return Taken::Item(item);
        }
        if state.closed {
            return Taken::Closed;
        }
        Taken::Empty
    }

    pub fn try_send(&self, value: Value) -> TrySendResult {
        match self.try_put(value, QueueItems::push_back) {
            Put::Sent => TrySendResult::Sent,
            Put::Closed(value) => TrySendResult::Closed(value),
            Put::Full(value) => TrySendResult::Full(value),
        }
    }

    /// Sends the item of `layout` whose words are at `src`, unless the queue
    /// is full, which returns false. A closed queue drops the item.
    ///
    /// # Safety
    ///
    /// `src` is aligned for `u64` and holds `layout.stride_words()`
    /// initialized words that encode a value of `layout`.
    pub unsafe fn send_plain_now(&self, layout: &'static PlainLayout, src: *const u64) -> bool {
        // SAFETY: the caller's contract.
        let put = self.try_put((), |items, ()| unsafe { items.push_plain(layout, src) });
        !matches!(put, Put::Full(()))
    }

    fn try_put<T>(&self, item: T, put: impl FnOnce(&mut QueueItems, T)) -> Put<T> {
        self.register_current_sender();
        let mut state = lock_mutex(&self.inner.state);
        if state.closed {
            return Put::Closed(item);
        }
        if state
            .capacity
            .is_some_and(|capacity| state.queue.len() >= capacity)
        {
            return Put::Full(item);
        }
        let was_empty = state.queue.is_empty();
        put(&mut state.queue, item);
        self.note_fill(&state);
        drop(state);
        if was_empty {
            self.wake_reactor_receivers_for_value();
        }
        notify_runtime_scheduler_if_started();
        Put::Sent
    }

    pub fn send(&self, value: Value) -> std::result::Result<(), Value> {
        match self.send_with_cancellation(value, None) {
            Ok(()) => Ok(()),
            Err(error) => Err(*error.into_value()),
        }
    }

    pub fn send_with_cancellation(
        &self,
        value: Value,
        cancellation: Option<&CancellationContext>,
    ) -> std::result::Result<(), SendValueError> {
        self.send_with_deadline(value, None, cancellation, false)
    }

    pub fn try_send_result(&self, value: Value) -> std::result::Result<(), SendValueError> {
        match self.try_send(value) {
            TrySendResult::Sent => Ok(()),
            TrySendResult::Closed(value) => Err(SendValueError::Closed(Box::new(value))),
            TrySendResult::Full(value) => Err(SendValueError::Full(Box::new(value))),
        }
    }

    pub fn send_with_timeout(
        &self,
        value: Value,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<std::result::Result<(), SendValueError>> {
        let deadline = deadline_from_timeout_labeled(timeout, "queue timeout")?;
        Ok(self.send_with_deadline(value, deadline, cancellation, false))
    }

    fn send_with_deadline(
        &self,
        mut value: Value,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
        fail_on_full: bool,
    ) -> std::result::Result<(), SendValueError> {
        loop {
            value = match self.try_send(value) {
                TrySendResult::Sent => return Ok(()),
                TrySendResult::Closed(value) => {
                    return Err(SendValueError::Closed(Box::new(value)))
                }
                TrySendResult::Full(value) if fail_on_full => {
                    return Err(SendValueError::Full(Box::new(value)));
                }
                TrySendResult::Full(value) => value,
            };

            match wait_for_runtime_scheduler(
                Vec::new(),
                false,
                vec![self.clone()],
                Vec::new(),
                deadline,
                cancellation,
            ) {
                RuntimeSchedulerWakeReason::Ready => {}
                RuntimeSchedulerWakeReason::TimedOut => {
                    return Err(SendValueError::TimedOut(Box::new(value)));
                }
                RuntimeSchedulerWakeReason::Cancelled => {
                    return Err(SendValueError::Cancelled(Box::new(value)));
                }
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn recv_with_cancellation(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<Value>> {
        Ok(
            match self.recv_result_with_cancellation(timeout, cancellation)? {
                RecvValueResult::Value(value) => Some(value),
                RecvValueResult::Closed
                | RecvValueResult::TimedOut
                | RecvValueResult::Cancelled => None,
            },
        )
    }

    pub fn recv_result_with_cancellation(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<RecvValueResult> {
        let deadline = deadline_from_timeout_labeled(timeout, "queue timeout")?;
        Ok(self.recv_result_with_deadline(deadline, cancellation))
    }

    fn recv_result_with_deadline(
        &self,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> RecvValueResult {
        loop {
            match self.try_recv() {
                TryRecvResult::Value(value) => {
                    if self.has_pending_values() {
                        yield_after_receive(self);
                    }
                    return RecvValueResult::Value(value);
                }
                TryRecvResult::Closed => return RecvValueResult::Closed,
                TryRecvResult::Empty => {}
            }
            match wait_for_runtime_scheduler(
                vec![self.clone()],
                false,
                Vec::new(),
                Vec::new(),
                deadline,
                cancellation,
            ) {
                RuntimeSchedulerWakeReason::Ready => {}
                RuntimeSchedulerWakeReason::TimedOut => return RecvValueResult::TimedOut,
                RuntimeSchedulerWakeReason::Cancelled => return RecvValueResult::Cancelled,
            }
        }
    }

    pub fn close(&self) {
        let mut state = lock_mutex(&self.inner.state);
        state.closed = true;
        self.note_fill(&state);
        drop(state);
        self.wake_closed_reactor_receivers();
        wake_reactor_subscribers(&self.inner.send_reactor_subscribers);
        notify_runtime_scheduler_if_started();
    }
}

fn closed_resource_error() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "resource is closed")
}

fn cancelled_resource_error() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled")
}

fn timeout_resource_error() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "operation timed out")
}

fn validate_udp_datagram_limit(max_bytes: usize) -> io::Result<usize> {
    if max_bytes == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "UDP reads require `max_bytes` to be greater than zero",
        ));
    }
    if max_bytes > MAX_UDP_DATAGRAM_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "UDP reads are limited to {} bytes per datagram",
                MAX_UDP_DATAGRAM_BYTES
            ),
        ));
    }
    Ok(max_bytes)
}

fn normalize_udp_send_error(error: io::Error) -> io::Error {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::EMSGSIZE) {
        return io::Error::new(
            io::ErrorKind::InvalidInput,
            "UDP datagram exceeds the platform send limit",
        );
    }
    error
}

pub fn create_dir_once(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::create_dir(path)
}

pub fn remove_file_checked(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "path is a directory",
            ));
        }
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    std::fs::remove_file(path)
}

fn deadline_from_timeout_with<F>(
    timeout: Option<StdDuration>,
    label: &str,
    now: Instant,
    checked_add: F,
) -> io::Result<Option<Instant>>
where
    F: FnOnce(Instant, StdDuration) -> Option<Instant>,
{
    match timeout {
        Some(duration) => checked_deadline_after_with(now, duration, label, checked_add).map(Some),
        None => Ok(None),
    }
}

fn deadline_from_timeout_labeled(
    timeout: Option<StdDuration>,
    label: &str,
) -> io::Result<Option<Instant>> {
    // A call with no timeout has no deadline and does not read the clock.
    if timeout.is_none() {
        return Ok(None);
    }
    deadline_from_timeout_with(timeout, label, Instant::now(), host_deadline_after)
}

fn deadline_from_timeout(timeout: Option<StdDuration>) -> io::Result<Option<Instant>> {
    deadline_from_timeout_labeled(timeout, "timeout")
}

fn check_deadline_and_cancellation(
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<()> {
    if cancellation.is_some_and(CancellationContext::is_cancelled) {
        return Err(cancelled_resource_error());
    }
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(timeout_resource_error());
    }
    Ok(())
}

fn acquire_protocol_operation<'a>(
    busy: &'a AtomicBool,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<ProtocolOperationGuard<'a>> {
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        if busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return Ok(ProtocolOperationGuard { busy });
        }
        if yield_now_current_lightweight_task().is_none() {
            thread::yield_now();
        }
    }
}

/// The earlier of `deadline` and `limit` from now.
fn deadline_capped(deadline: Option<Instant>, limit: StdDuration) -> Option<Instant> {
    match Instant::now().checked_add(limit) {
        Some(cap) => Some(deadline.map_or(cap, |deadline| deadline.min(cap))),
        None => deadline,
    }
}

/// Takes a protocol stream for `close`. When no other operation holds it,
/// this returns the stream with the operation guard, for an orderly close.
/// When one does, the stream is marked closed and its socket is shut down
/// as soon as it is back in its slot, which wakes the operation's wait so
/// that it ends; `close` then returns `None` and never waits unbounded.
fn take_protocol_stream_for_close<'a, T>(
    busy: &'a AtomicBool,
    closed: &AtomicBool,
    slot: &Mutex<Option<T>>,
    shutdown: impl Fn(&T),
) -> Option<(ProtocolOperationGuard<'a>, T)> {
    let limit = Instant::now().checked_add(PROTOCOL_CLOSE_WAIT);
    loop {
        if busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            let operation = ProtocolOperationGuard { busy };
            let stream = lock_mutex(slot).take();
            closed.store(true, Ordering::Release);
            return stream.map(|stream| (operation, stream));
        }
        closed.store(true, Ordering::Release);
        if let Some(stream) = lock_mutex(slot).as_ref() {
            shutdown(stream);
            return None;
        }
        if limit.is_some_and(|limit| Instant::now() >= limit) {
            return None;
        }
        if yield_now_current_lightweight_task().is_none() {
            thread::yield_now();
        }
    }
}

fn shutdown_tls_stream(stream: &TlsStreamKind) {
    let _ = match stream {
        TlsStreamKind::Client(stream) => stream.sock.shutdown(Shutdown::Both),
        TlsStreamKind::Server(stream) => stream.sock.shutdown(Shutdown::Both),
    };
}

fn shutdown_websocket(socket: &WebSocketStateKind) {
    let _ = match socket {
        WebSocketStateKind::Plain(socket) => socket.get_ref().shutdown(Shutdown::Both),
        WebSocketStateKind::MaybeTls(socket) => match socket.get_ref() {
            MaybeTlsStream::Plain(stream) => stream.shutdown(Shutdown::Both),
            MaybeTlsStream::Rustls(stream) => stream.get_ref().shutdown(Shutdown::Both),
            _ => Ok(()),
        },
    };
}

fn tls_handshake_deadline_with<F>(
    deadline: Option<Instant>,
    now: Instant,
    checked_add: F,
) -> io::Result<Option<Instant>>
where
    F: FnOnce(Instant, StdDuration) -> Option<Instant>,
{
    let cap = checked_deadline_after_with(
        now,
        DEFAULT_TLS_HANDSHAKE_TIMEOUT,
        "TLS handshake timeout",
        checked_add,
    )?;
    Ok(Some(
        deadline.map_or(cap, |deadline| std::cmp::min(deadline, cap)),
    ))
}

fn tls_handshake_deadline(deadline: Option<Instant>) -> io::Result<Option<Instant>> {
    tls_handshake_deadline_with(deadline, Instant::now(), host_deadline_after)
}

fn duration_to_poll_timeout(duration: StdDuration) -> libc::c_int {
    if duration.is_zero() {
        return 0;
    }
    let millis = duration.as_millis();
    if millis > i32::MAX as u128 {
        i32::MAX
    } else {
        millis as libc::c_int
    }
}

fn next_wait_slice(
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<StdDuration>> {
    if cancellation.is_some_and(|context| context.is_cancelled()) {
        return Err(cancelled_resource_error());
    }

    let poll_slice = StdDuration::from_millis(50);
    match deadline {
        Some(deadline) => {
            let now = Instant::now();
            if now >= deadline {
                Err(timeout_resource_error())
            } else {
                Ok(Some(std::cmp::min(
                    deadline.saturating_duration_since(now),
                    poll_slice,
                )))
            }
        }
        None if cancellation.is_some() => Ok(Some(poll_slice)),
        None => Ok(None),
    }
}

/// Whether an accept failed for the one connection it took, which the
/// peer gave up on before it was accepted, so the listener goes on.
fn is_transient_accept_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::Interrupted
    )
}

fn is_would_block_or_timed_out(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// A duplicate of a socket handle for a wait with its lock released. While
/// the task waits, another task on the same worker may use or close the
/// socket; the duplicate keeps the descriptor the wait polls open, so it
/// is never closed and reused under the wait. A Windows duplicate starts
/// in blocking mode, and a wait only polls it.
trait WaitHandle: Sized {
    fn wait_handle(&self) -> io::Result<Self>;
}

impl WaitHandle for StdTcpListener {
    fn wait_handle(&self) -> io::Result<Self> {
        self.try_clone()
    }
}

impl WaitHandle for StdUdpSocket {
    fn wait_handle(&self) -> io::Result<Self> {
        self.try_clone()
    }
}

fn is_retryable_network_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

#[cfg(unix)]
fn set_fd_nonblocking(fd: libc::c_int, enabled: bool) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut updated = flags;
    if enabled {
        updated |= libc::O_NONBLOCK;
    } else {
        updated &= !libc::O_NONBLOCK;
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, updated) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn set_process_pipe_nonblocking<P: AsRawFd>(pipe: &P, enabled: bool) -> io::Result<()> {
    set_fd_nonblocking(pipe.as_raw_fd(), enabled)
}

fn timeout_deadline(timeout: Option<StdDuration>) -> io::Result<Option<Instant>> {
    deadline_from_timeout(timeout)
}

fn ensure_rustls_crypto_provider() {
    static INSTALL_PROVIDER: Once = Once::new();
    INSTALL_PROVIDER.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn wait_for_fd_event(
    fd: RawIo,
    events: i16,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<()> {
    if let Some(reason) = yield_current_lightweight_wait(TaskWaitRegistration {
        recv_channels: Vec::new(),
        ignore_closed_recv_channels: false,
        send_channels: Vec::new(),
        task_waits: Vec::new(),
        deadline,
        cancellation: cancellation.cloned(),
        fd_wait: Some(FdWaitRegistration { fd, events }),
    }) {
        return match reason {
            RuntimeSchedulerWakeReason::Ready => Ok(()),
            RuntimeSchedulerWakeReason::TimedOut => Err(timeout_resource_error()),
            RuntimeSchedulerWakeReason::Cancelled => Err(cancelled_resource_error()),
        };
    }

    loop {
        let slice = next_wait_slice(deadline, cancellation)?;
        let timeout_ms = match slice {
            Some(slice) => duration_to_poll_timeout(slice),
            None => -1,
        };
        match host_io::poll_one(fd, events, timeout_ms) {
            Ok(true) => return Ok(()),
            Ok(false) => {
                if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    return Err(timeout_resource_error());
                }
                if deadline.is_none() && cancellation.is_none() {
                    return Err(timeout_resource_error());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn wait_for_tls_listener_progress(
    listener_fd: RawIo,
    pending_empty: bool,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<()> {
    if pending_empty {
        wait_for_fd_event(listener_fd, host_io::POLLIN, deadline, cancellation)
    } else {
        let slice = next_wait_slice(deadline, cancellation)?
            .unwrap_or_else(|| StdDuration::from_millis(50));
        let wait_deadline = Instant::now().checked_add(slice);
        match wait_for_fd_event(listener_fd, host_io::POLLIN, wait_deadline, cancellation) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => Ok(()),
            Err(error) => Err(error),
        }
    }
}

pub fn io_decode_utf8(bytes: &[u8]) -> io::Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("received non-UTF-8 data: {}", error),
        )
    })
}

/// The text of a line of `bytes` without its line ending, in one copy.
/// The whole line is checked, so a line that is not UTF-8 reports the
/// same error as `io_decode_utf8` does.
fn decode_trimmed_line(bytes: &[u8]) -> io::Result<String> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text
            .trim_end_matches('\n')
            .trim_end_matches('\r')
            .to_string()),
        Err(_) => io_decode_utf8(bytes),
    }
}

fn trim_line_endings(text: String) -> String {
    text.trim_end_matches('\n')
        .trim_end_matches('\r')
        .to_string()
}

pub fn read_all_limit_error(label: &str, limit: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{} exceeded the supported read_all limit of {} bytes",
            label, limit
        ),
    )
}

fn requested_read_limit_error(label: &str, limit: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "{} exceeds the supported read limit of {} bytes",
            label, limit
        ),
    )
}

fn validate_requested_read_size(label: &str, count: usize) -> io::Result<usize> {
    if count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} requires a byte count greater than zero", label),
        ));
    }
    if count > MAX_STREAM_READ_BYTES {
        return Err(requested_read_limit_error(label, MAX_STREAM_READ_BYTES));
    }
    Ok(count)
}

fn validate_read_line_capacity_with_limit(buffer_len: usize, limit: usize) -> io::Result<()> {
    if buffer_len >= limit {
        return Err(read_all_limit_error("network read_line", limit));
    }
    Ok(())
}

fn validate_read_line_capacity(buffer_len: usize) -> io::Result<()> {
    validate_read_line_capacity_with_limit(buffer_len, MAX_STREAM_READ_BYTES)
}

fn push_limited_bytes_with_limit(
    contents: &mut Vec<u8>,
    chunk: &[u8],
    label: &str,
    limit: usize,
) -> io::Result<()> {
    if contents.len().saturating_add(chunk.len()) > limit {
        return Err(read_all_limit_error(label, limit));
    }
    contents.extend_from_slice(chunk);
    Ok(())
}

fn push_limited_bytes(contents: &mut Vec<u8>, chunk: &[u8], label: &str) -> io::Result<()> {
    push_limited_bytes_with_limit(contents, chunk, label, MAX_STREAM_READ_BYTES)
}

fn read_all_from_reader_with_limit<R: Read>(
    reader: &mut R,
    label: &str,
    limit: usize,
) -> io::Result<Vec<u8>> {
    let mut limited = reader.take((limit as u64).saturating_add(1));
    let mut contents = Vec::new();
    limited.read_to_end(&mut contents)?;
    if contents.len() > limit {
        return Err(read_all_limit_error(label, limit));
    }
    Ok(contents)
}

#[cfg(not(unix))]
pub fn read_all_from_reader<R: Read>(reader: &mut R, label: &str) -> io::Result<Vec<u8>> {
    read_all_from_reader_with_limit(reader, label, MAX_STREAM_READ_BYTES)
}

fn validate_regular_file_remaining_size(
    file: &mut StdFile,
    label: &str,
    limit: usize,
) -> io::Result<()> {
    let Some(metadata) = file.metadata().ok().filter(|metadata| metadata.is_file()) else {
        return Ok(());
    };
    let Ok(position) = file.stream_position() else {
        return Ok(());
    };
    if metadata.len().saturating_sub(position) > limit as u64 {
        return Err(read_all_limit_error(label, limit));
    }
    Ok(())
}

fn read_std_file_with_limit(file: &mut StdFile, label: &str, limit: usize) -> io::Result<Vec<u8>> {
    validate_regular_file_remaining_size(file, label, limit)?;
    read_all_from_reader_with_limit(file, label, limit)
}

pub fn read_file_limited(path: &str, label: &str) -> io::Result<Vec<u8>> {
    let mut file = StdFile::open(path)?;
    read_std_file_with_limit(&mut file, label, MAX_FILESYSTEM_READ_BYTES)
}

fn read_tls_config_file(path: &str, label: &str) -> io::Result<Vec<u8>> {
    let mut file = StdFile::open(path)?;
    read_std_file_with_limit(&mut file, label, MAX_TLS_CONFIG_BYTES)
}

fn is_http_tchar(byte: u8) -> bool {
    matches!(
        byte,
        b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_'
            | b'`' | b'|' | b'~' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z'
    )
}

fn validate_http_method(method: &str) -> io::Result<()> {
    if method.is_empty() || method.bytes().any(|byte| !is_http_tchar(byte)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid HTTP method `{}`", method),
        ));
    }
    Ok(())
}

fn validate_http_status_code(status: i32) -> io::Result<()> {
    if !(100..=999).contains(&status) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "HTTP status code must be between 100 and 999, found {}",
                status
            ),
        ));
    }
    Ok(())
}

fn validate_http_header_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name.bytes().any(|byte| !is_http_tchar(byte)) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid HTTP header name `{}`", name),
        ));
    }
    Ok(())
}

fn validate_http_header_value(value: &str) -> io::Result<()> {
    if value.bytes().any(|byte| {
        matches!(byte, b'\r' | b'\n')
            || (byte < 0x20 && byte != b'\t')
            || byte == 0x7f
            || byte >= 0x80
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "HTTP header values may not contain control characters",
        ));
    }
    Ok(())
}

fn validate_http_headers(headers: &[(String, String)]) -> io::Result<()> {
    for (name, value) in headers {
        validate_http_header_name(name)?;
        validate_http_header_value(value)?;
    }
    Ok(())
}

fn read_line_with_fd_deadline<R>(
    reader: &mut R,
    fd: RawIo,
    readiness_events: i16,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<String>>
where
    R: Read,
{
    let mut buffer = Vec::new();
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        validate_read_line_capacity(buffer.len())?;
        let mut byte = [0u8; 1];
        match reader.read(&mut byte) {
            Ok(0) if buffer.is_empty() => return Ok(None),
            Ok(0) => break,
            Ok(_) => {
                buffer.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            Err(error) if is_retryable_network_error(&error) => {
                wait_for_fd_event(fd, readiness_events, deadline, cancellation)?;
            }
            Err(error) => return Err(error),
        }
    }

    Ok(Some(decode_trimmed_line(&buffer)?))
}

fn read_line_with_deadline<R>(
    reader: &mut R,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<String>>
where
    R: Read + AsRawFd,
{
    read_line_with_fd_deadline(
        reader,
        reader.as_raw_fd(),
        host_io::POLLIN,
        deadline,
        cancellation,
    )
}

/// What a socket's buffered `read_line` received past its line, and whether
/// its last read came back short, which on a stream socket means the read
/// took everything the socket had.
#[derive(Default)]
struct ReadAheadBuffer {
    bytes: Vec<u8>,
    drained: bool,
    /// Where reads land before they join `bytes`, zeroed once per socket.
    chunk: Vec<u8>,
}

/// A socket together with the bytes a buffered `read_line` received past
/// its line. Reads serve those bytes first, so reading ahead never reorders
/// what the socket received.
struct ReadAhead<'a, R> {
    stream: &'a mut R,
    pending: &'a mut Vec<u8>,
}

impl<R: Read> Read for ReadAhead<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.pending.is_empty() {
            return self.stream.read(buffer);
        }
        let count = buffer.len().min(self.pending.len());
        buffer[..count].copy_from_slice(&self.pending[..count]);
        self.pending.drain(..count);
        Ok(count)
    }
}

impl<R: AsRawFd> AsRawFd for ReadAhead<'_, R> {
    fn as_raw_fd(&self) -> RawIo {
        self.stream.as_raw_fd()
    }
}

/// Reads one line a chunk at a time, keeping the bytes past it in `pending`
/// for the socket's next read. It returns the same lines and enforces the
/// same length limit as `read_line_with_deadline`, which reads a byte per
/// call.
fn read_line_with_read_ahead<R>(
    stream: &mut R,
    pending: &mut ReadAheadBuffer,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<String>>
where
    R: Read + AsRawFd,
{
    let fd = stream.as_raw_fd();
    read_line_with_fd_read_ahead(stream, fd, pending, deadline, cancellation)
}

fn read_line_with_fd_read_ahead<R>(
    stream: &mut R,
    fd: RawIo,
    buffer: &mut ReadAheadBuffer,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<String>>
where
    R: Read,
{
    fn take_line(pending: &mut Vec<u8>, end: usize) -> io::Result<Option<String>> {
        let text = decode_trimmed_line(&pending[..end]);
        pending.drain(..end);
        Ok(Some(text?))
    }

    let mut searched = 0;
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        let pending = &mut buffer.bytes;
        if let Some(offset) = memchr::memchr(b'\n', &pending[searched..]) {
            let newline = searched + offset;
            validate_read_line_capacity(newline)?;
            return take_line(pending, newline + 1);
        }
        searched = pending.len();
        validate_read_line_capacity(searched)?;
        if std::mem::take(&mut buffer.drained) {
            // The last read took all the socket had, so a read now would
            // only report that it would block. Waiting first is safe: the
            // reactor checks readiness when the wait registers.
            wait_for_fd_event(fd, host_io::POLLIN, deadline, cancellation)?;
            continue;
        }
        if buffer.chunk.is_empty() {
            buffer.chunk = vec![0u8; 4096];
        }
        match stream.read(&mut buffer.chunk) {
            Ok(0) if buffer.bytes.is_empty() => return Ok(None),
            Ok(0) => return take_line(&mut buffer.bytes, searched),
            Ok(bytes) => {
                buffer.bytes.extend_from_slice(&buffer.chunk[..bytes]);
                buffer.drained = bytes < buffer.chunk.len();
            }
            Err(error) if is_retryable_network_error(&error) => {
                wait_for_fd_event(fd, host_io::POLLIN, deadline, cancellation)?;
            }
            Err(error) => return Err(error),
        }
    }
}

fn read_exact_with_fd_deadline<R>(
    reader: &mut R,
    fd: RawIo,
    count: usize,
    readiness_events: i16,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Vec<u8>>
where
    R: Read,
{
    validate_requested_read_size("read_exact(...)", count)?;
    let mut buffer = vec![0u8; count];
    let mut offset = 0;
    while offset < count {
        check_deadline_and_cancellation(deadline, cancellation)?;
        match reader.read(&mut buffer[offset..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "stream closed before reading the requested number of bytes",
                ))
            }
            Ok(bytes) => offset += bytes,
            Err(error) if is_retryable_network_error(&error) => {
                wait_for_fd_event(fd, readiness_events, deadline, cancellation)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(buffer)
}

fn read_exact_with_deadline<R>(
    reader: &mut R,
    count: usize,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Vec<u8>>
where
    R: Read + AsRawFd,
{
    read_exact_with_fd_deadline(
        reader,
        reader.as_raw_fd(),
        count,
        host_io::POLLIN,
        deadline,
        cancellation,
    )
}

fn read_some_with_fd_deadline<R>(
    reader: &mut R,
    fd: RawIo,
    max_bytes: usize,
    readiness_events: i16,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<Vec<u8>>>
where
    R: Read,
{
    let max_bytes = validate_requested_read_size("read_bytes(...)", max_bytes)?;
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        match read_some_once(reader, max_bytes) {
            Err(error) if is_retryable_network_error(&error) => {
                wait_for_fd_event(fd, readiness_events, deadline, cancellation)?;
            }
            read => return read,
        }
    }
}

/// One read of at most `max_bytes`: the bytes, or `None` at the end of
/// the stream. A bounded read is usually far shorter than its bound, so
/// it reads into this thread's zeroed scratch and copies out only the
/// bytes it got, rather than zeroing a buffer of the bound for each read.
/// The scratch is back in place before a wait, which may run another
/// task's read on this thread.
fn read_some_once<R>(reader: &mut R, max_bytes: usize) -> io::Result<Option<Vec<u8>>>
where
    R: Read,
{
    if max_bytes > READ_SCRATCH_BYTES {
        let mut buffer = vec![0u8; max_bytes];
        return reader.read(&mut buffer).map(|bytes| {
            (bytes > 0).then(|| {
                buffer.truncate(bytes);
                buffer
            })
        });
    }
    let mut scratch = READ_SCRATCH.take();
    if scratch.len() < max_bytes {
        scratch.resize(max_bytes, 0);
    }
    let read = reader
        .read(&mut scratch[..max_bytes])
        .map(|bytes| (bytes > 0).then(|| scratch[..bytes].to_vec()));
    READ_SCRATCH.set(scratch);
    read
}

/// The largest bound [`read_some_with_fd_deadline`] reads into its
/// thread's scratch; a larger one reads into a buffer of its own.
const READ_SCRATCH_BYTES: usize = 64 * 1024;

thread_local! {
    static READ_SCRATCH: std::cell::Cell<Vec<u8>> = const { std::cell::Cell::new(Vec::new()) };
}

fn read_some_with_deadline<R>(
    reader: &mut R,
    max_bytes: usize,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<Vec<u8>>>
where
    R: Read + AsRawFd,
{
    read_some_with_fd_deadline(
        reader,
        reader.as_raw_fd(),
        max_bytes,
        host_io::POLLIN,
        deadline,
        cancellation,
    )
}

fn read_all_with_fd_deadline<R>(
    reader: &mut R,
    fd: RawIo,
    readiness_events: i16,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Vec<u8>>
where
    R: Read,
{
    let mut contents = Vec::new();
    loop {
        let mut chunk = [0u8; 4096];
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(bytes) => push_limited_bytes(&mut contents, &chunk[..bytes], "network read_all")?,
            Err(error) if is_retryable_network_error(&error) => {
                wait_for_fd_event(fd, readiness_events, deadline, cancellation)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(contents)
}

fn read_all_with_deadline<R>(
    reader: &mut R,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Vec<u8>>
where
    R: Read + AsRawFd,
{
    read_all_with_fd_deadline(
        reader,
        reader.as_raw_fd(),
        host_io::POLLIN,
        deadline,
        cancellation,
    )
}

fn write_all_with_fd_deadline<W>(
    writer: &mut W,
    fd: RawIo,
    bytes: &[u8],
    readiness_events: i16,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<()>
where
    W: Write,
{
    let mut written = 0usize;
    while written < bytes.len() {
        match writer.write(&bytes[written..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "stream ended before enough bytes were written",
                ));
            }
            Ok(count) => {
                written += count;
            }
            Err(error) if is_retryable_network_error(&error) => {
                wait_for_fd_event(fd, readiness_events, deadline, cancellation)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn write_all_with_deadline<W>(
    writer: &mut W,
    bytes: &[u8],
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<()>
where
    W: Write + AsRawFd,
{
    write_all_with_fd_deadline(
        writer,
        writer.as_raw_fd(),
        bytes,
        host_io::POLLOUT,
        deadline,
        cancellation,
    )
}

// Used by tests that need Unix.
#[cfg_attr(not(unix), allow(dead_code))]
#[cfg(test)]
fn load_tls_server_config(
    cert_pem_path: &str,
    key_pem_path: &str,
) -> io::Result<Arc<ServerConfig>> {
    let cert_pem = read_tls_config_file(cert_pem_path, "TLS certificate PEM")?;
    let key_pem = read_tls_config_file(key_pem_path, "TLS private key PEM")?;
    build_tls_server_config(cert_pem, key_pem)
}

fn build_tls_server_config(cert_pem: Vec<u8>, key_pem: Vec<u8>) -> io::Result<Arc<ServerConfig>> {
    ensure_rustls_crypto_provider();
    let cert_chain = CertificateDer::pem_slice_iter(&cert_pem)
        .collect::<std::result::Result<Vec<CertificateDer<'static>>, _>>()
        .map_err(io::Error::other)?;
    let Some(private_key) = PrivateKeyDer::pem_slice_iter(&key_pem).next() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TLS private key PEM did not contain a key",
        ));
    };
    let private_key = private_key.map_err(io::Error::other)?;
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(cert_chain, private_key)
        .map_err(io::Error::other)?;
    Ok(Arc::new(config))
}

#[cfg(test)]
// Used by tests that need Unix.
#[cfg_attr(not(unix), allow(dead_code))]
fn load_tls_root_store(ca_pem_path: Option<&str>) -> io::Result<RootCertStore> {
    let pem = ca_pem_path
        .filter(|path| !path.is_empty())
        .map(|path| read_tls_config_file(path, "TLS CA PEM"))
        .transpose()?;
    build_tls_root_store(pem)
}

/// The roots a TLS client trusts: the certificates of `ca_pem` alone when
/// the caller names a CA file, and the built-in roots otherwise. A CA file
/// that holds no certificate is an error, not a fall back to the built-in
/// roots.
fn build_tls_root_store(ca_pem: Option<Vec<u8>>) -> io::Result<RootCertStore> {
    ensure_rustls_crypto_provider();
    let mut roots = RootCertStore::empty();
    let Some(pem) = ca_pem else {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        return Ok(roots);
    };
    for certificate in CertificateDer::pem_slice_iter(&pem) {
        let certificate = certificate.map_err(io::Error::other)?;
        roots.add(certificate).map_err(io::Error::other)?;
    }
    if roots.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "TLS CA PEM did not contain a certificate",
        ));
    }
    Ok(roots)
}

const MAX_HTTP_HEADERS: usize = 64;
const MAX_HTTP_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const HTTP_MESSAGE_TOO_LARGE_PREFIX: &str = "HTTP message exceeds the supported size limit";
const HTTP_HEADERS_TOO_LARGE_PREFIX: &str = "HTTP request exceeded the supported header count";

fn http_message_too_large_error_with_limit(limit: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{} of {} bytes", HTTP_MESSAGE_TOO_LARGE_PREFIX, limit),
    )
}

#[cfg(test)]
fn http_message_too_large_error() -> io::Error {
    http_message_too_large_error_with_limit(MAX_HTTP_MESSAGE_BYTES)
}

fn is_http_message_too_large_error(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::InvalidData
        && error.to_string().starts_with(HTTP_MESSAGE_TOO_LARGE_PREFIX)
}

fn http_headers_too_large_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{} of {} headers",
            HTTP_HEADERS_TOO_LARGE_PREFIX, MAX_HTTP_HEADERS
        ),
    )
}

fn is_http_headers_too_large_error(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::InvalidData
        && error.to_string().starts_with(HTTP_HEADERS_TOO_LARGE_PREFIX)
}

fn is_http_bad_request_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
    ) && !is_http_message_too_large_error(error)
        && !is_http_headers_too_large_error(error)
}

fn http_reason_phrase(status: i32) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        426 => "Upgrade Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

fn http_header_name_eq(name: &str, expected: &str) -> bool {
    name.eq_ignore_ascii_case(expected)
}

fn parse_http_headers(headers: &[httparse::Header<'_>]) -> io::Result<Vec<(String, String)>> {
    headers
        .iter()
        .map(|header| {
            let value = std::str::from_utf8(header.value).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("received non-UTF-8 HTTP header value: {}", error),
                )
            })?;
            Ok((header.name.to_string(), value.to_string()))
        })
        .collect()
}

#[cfg(test)]
fn parse_http_content_length(headers: &[(String, String)]) -> io::Result<Option<usize>> {
    let mut content_length = None;
    for (name, value) in headers {
        if http_header_name_eq(name, "Transfer-Encoding") && !value.eq_ignore_ascii_case("identity")
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Aura HTTP currently does not support transfer-encoding other than identity",
            ));
        }
        if http_header_name_eq(name, "Content-Length") {
            let parsed = parse_http_content_length_value(value).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid HTTP content length `{}`: {}", value, error),
                )
            })?;
            if let Some(existing) = content_length {
                if existing != parsed {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "conflicting HTTP content-length headers",
                    ));
                }
            } else {
                content_length = Some(parsed);
            }
        }
    }
    Ok(content_length)
}

// Rust's integer parsers accept a leading `+`, but HTTP lengths are bare
// digits. Accepting more than a front proxy would lets the two disagree on
// where a message ends.
fn parse_http_content_length_value(value: &str) -> std::result::Result<usize, String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("expected decimal digits".to_string());
    }
    value.parse::<usize>().map_err(|error| error.to_string())
}

fn parse_http_chunk_size(value: &str) -> std::result::Result<usize, String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("expected hexadecimal digits".to_string());
    }
    usize::from_str_radix(value, 16).map_err(|error| error.to_string())
}

fn parse_http_body_framing(
    headers: &[(String, String)],
    default: HttpBodyFraming,
) -> io::Result<HttpBodyFraming> {
    let content_length = headers
        .iter()
        .filter(|(name, _)| http_header_name_eq(name, "Content-Length"))
        .try_fold(None, |current, (_, value)| {
            let parsed = parse_http_content_length_value(value).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid HTTP content length `{value}`: {error}"),
                )
            })?;
            match current {
                Some(existing) if existing != parsed => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "conflicting HTTP content-length headers",
                )),
                Some(existing) => Ok(Some(existing)),
                None => Ok(Some(parsed)),
            }
        })?;
    let has_transfer_encoding = headers
        .iter()
        .any(|(name, _)| http_header_name_eq(name, "Transfer-Encoding"));
    if has_transfer_encoding && content_length.is_some() {
        // A reader that honours one header and one that honours the other
        // would split the stream differently.
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP message cannot combine transfer-encoding with content-length",
        ));
    }
    let transfer_codings = headers
        .iter()
        .filter(|(name, _)| http_header_name_eq(name, "Transfer-Encoding"))
        .flat_map(|(_, value)| value.split(','))
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty() && value != "identity")
        .collect::<Vec<_>>();
    if transfer_codings.is_empty() {
        return Ok(content_length
            .map(HttpBodyFraming::ContentLength)
            .unwrap_or(default));
    }
    if transfer_codings.as_slice() == ["chunked"] {
        return Ok(HttpBodyFraming::Chunked);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "unsupported HTTP transfer-encoding `{}`",
            transfer_codings.join(", ")
        ),
    ))
}

fn push_http_chunk_with_limit(buffer: &mut Vec<u8>, chunk: &[u8], limit: usize) -> io::Result<()> {
    if buffer.len().saturating_add(chunk.len()) > limit {
        return Err(http_message_too_large_error_with_limit(limit));
    }
    buffer.extend_from_slice(chunk);
    Ok(())
}

fn find_http_crlf(bytes: &[u8], start: usize) -> Option<usize> {
    bytes
        .get(start..)?
        .windows(2)
        .position(|window| window == b"\r\n")
        .map(|offset| start + offset)
}

/// The longest chunk-size line, extensions included, a chunked body may
/// have.
const MAX_HTTP_CHUNK_LINE_BYTES: usize = 4096;

/// The most bytes of trailer fields a chunked body may end with.
const MAX_HTTP_TRAILER_BYTES: usize = 16 * 1024;

fn invalid_chunked_body(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Decodes a chunked body as its bytes arrive. Each step resumes where the
/// last complete chunk ended, so a body that arrives in many reads is read
/// once, not again from its start after every read.
#[derive(Default)]
struct ChunkedBodyDecoder {
    /// Where the next chunk-size line starts, once a step has run.
    cursor: Option<usize>,
    body: Vec<u8>,
    /// Inside the trailer: where the next trailer line starts.
    trailer: Option<usize>,
}

impl ChunkedBodyDecoder {
    /// The whole body once `buffer`, whose chunked body starts at `start`,
    /// holds all of it, or `None` while more is to come.
    fn step(&mut self, buffer: &[u8], start: usize, limit: usize) -> io::Result<Option<Vec<u8>>> {
        let mut cursor = *self.cursor.get_or_insert(start);
        loop {
            if let Some(trailer_start) = self.trailer {
                return self.trailer_step(buffer, trailer_start, limit);
            }
            let Some(line_end) = find_http_crlf(buffer, cursor) else {
                if buffer.len().saturating_sub(cursor) > MAX_HTTP_CHUNK_LINE_BYTES {
                    return Err(invalid_chunked_body("HTTP chunk-size line is too long"));
                }
                return Ok(None);
            };
            let line = &buffer[cursor..line_end];
            if line.len() > MAX_HTTP_CHUNK_LINE_BYTES {
                return Err(invalid_chunked_body("HTTP chunk-size line is too long"));
            }
            let (size_bytes, extension) = match line.iter().position(|byte| *byte == b';') {
                Some(at) => (&line[..at], Some(&line[at + 1..])),
                None => (line, None),
            };
            // The size is bare hex digits: no sign, no space and no bare CR
            // or LF that another reader might take differently.
            let size_text = std::str::from_utf8(size_bytes).map_err(|error| {
                invalid_chunked_body(format!("invalid chunk-size line: {error}"))
            })?;
            let size = parse_http_chunk_size(size_text).map_err(|error| {
                invalid_chunked_body(format!(
                    "invalid HTTP chunk size `{}`: {error}",
                    size_text.escape_debug()
                ))
            })?;
            if extension.is_some_and(|extension| {
                extension
                    .iter()
                    .any(|byte| *byte != b'\t' && !(0x20..0x7f).contains(byte))
            }) {
                return Err(invalid_chunked_body(
                    "invalid HTTP chunk extension: control bytes are not allowed",
                ));
            }
            let data_start = line_end + 2;
            if size == 0 {
                self.trailer = Some(data_start);
                self.cursor = Some(data_start);
                continue;
            }
            if self.body.len().saturating_add(size) > limit {
                return Err(http_message_too_large_error_with_limit(limit));
            }
            let Some(chunk_end) = data_start.checked_add(size) else {
                return Err(http_message_too_large_error_with_limit(limit));
            };
            if buffer.len() < chunk_end.saturating_add(2) {
                return Ok(None);
            }
            if buffer.get(chunk_end..chunk_end + 2) != Some(b"\r\n") {
                return Err(invalid_chunked_body(
                    "HTTP chunk data was not followed by CRLF",
                ));
            }
            self.body.extend_from_slice(&buffer[data_start..chunk_end]);
            cursor = chunk_end + 2;
            self.cursor = Some(cursor);
        }
    }

    /// Reads trailer lines from `at`: each is a field line ending in CRLF,
    /// and an empty line ends the body.
    fn trailer_step(
        &mut self,
        buffer: &[u8],
        mut at: usize,
        limit: usize,
    ) -> io::Result<Option<Vec<u8>>> {
        let trailer_start = self.cursor.unwrap_or(at);
        let cap = limit.min(MAX_HTTP_TRAILER_BYTES);
        loop {
            let Some(line_end) = find_http_crlf(buffer, at) else {
                if buffer.len().saturating_sub(trailer_start) > cap {
                    return Err(http_message_too_large_error_with_limit(limit));
                }
                self.trailer = Some(at);
                return Ok(None);
            };
            if line_end - trailer_start > cap {
                return Err(http_message_too_large_error_with_limit(limit));
            }
            let line = &buffer[at..line_end];
            if line.is_empty() {
                return Ok(Some(std::mem::take(&mut self.body)));
            }
            let valid = match line.iter().position(|byte| *byte == b':') {
                Some(colon) => {
                    colon > 0
                        && line[..colon].iter().all(|byte| is_http_tchar(*byte))
                        && line[colon + 1..].iter().all(|byte| {
                            *byte == b'\t' || (0x20..0x7f).contains(byte) || *byte >= 0x80
                        })
                }
                None => false,
            };
            if !valid {
                return Err(invalid_chunked_body("invalid HTTP trailer field"));
            }
            at = line_end + 2;
        }
    }
}

#[cfg(test)]
fn try_decode_chunked_http_body_with_limit(
    buffer: &[u8],
    start: usize,
    limit: usize,
) -> io::Result<Option<Vec<u8>>> {
    ChunkedBodyDecoder::default().step(buffer, start, limit)
}

#[cfg(test)]
fn try_decode_chunked_http_body(buffer: &[u8], start: usize) -> io::Result<Option<Vec<u8>>> {
    try_decode_chunked_http_body_with_limit(buffer, start, MAX_HTTP_MESSAGE_BYTES)
}

fn parse_http_request_head(buffer: &[u8]) -> io::Result<Option<HttpRequestHead>> {
    let mut raw_headers = [httparse::EMPTY_HEADER; MAX_HTTP_HEADERS];
    let mut request = HttpParseRequest::new(&mut raw_headers);
    match request.parse(buffer).map_err(|error| match error {
        httparse::Error::TooManyHeaders => http_headers_too_large_error(),
        other => io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid HTTP request: {}", other),
        ),
    })? {
        HttpParseStatus::Complete(header_len) => {
            // Every line of the head ends in CRLF: a bare LF, which some
            // readers take as a line end and others do not, is refused.
            let head = &buffer[..header_len];
            if memchr::memchr_iter(b'\n', head).any(|at| at == 0 || head[at - 1] != b'\r') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid HTTP request: a line of the head does not end with CRLF",
                ));
            }
            let method = request
                .method
                .ok_or(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "HTTP request missing method",
                ))?
                .to_string();
            let path = request
                .path
                .ok_or(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "HTTP request missing path",
                ))?
                .to_string();
            let headers = parse_http_headers(request.headers)?;
            let framing = parse_http_body_framing(&headers, HttpBodyFraming::ContentLength(0))?;
            Ok(Some((header_len, method, path, headers, framing)))
        }
        HttpParseStatus::Partial => Ok(None),
    }
}

/// Runs an HTTP/1.1 parsing or rendering step on the calling task. These
/// steps are iterative and use a few KB of stack (`httparse` keeps at most
/// `MAX_HTTP_HEADERS` header slices), so unlike TLS and WebSocket steps
/// they do not need the protocol-step service's larger stacks, and skipping
/// its hand-off saves two thread wakes per step.
fn run_http_step_before<T>(
    operation: impl FnOnce() -> io::Result<T>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<T> {
    check_deadline_and_cancellation(deadline, cancellation)?;
    let result = operation()?;
    check_deadline_and_cancellation(deadline, cancellation)?;
    Ok(result)
}

fn parse_http_request_head_step(
    buffer: &[u8],
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<HttpRequestHead>> {
    run_http_step_before(|| parse_http_request_head(buffer), deadline, cancellation)
}

fn decode_chunked_http_body_step(
    decoder: &mut ChunkedBodyDecoder,
    buffer: &[u8],
    start: usize,
    limit: usize,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<Vec<u8>>> {
    run_http_step_before(
        || decoder.step(buffer, start, limit),
        deadline,
        cancellation,
    )
}

/// The longest request head the server reads.
const MAX_HTTP_REQUEST_HEAD_BYTES: usize = 64 * 1024;

fn read_http_request_from_stream_with_limit(
    stream: &mut StdTcpStream,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
    message_limit: usize,
) -> io::Result<HttpRequestParts> {
    let mut buffer = Vec::new();
    // Where the search for the blank line that ends the head resumes. The
    // head is parsed once it is whole, not again after every read.
    let mut head_scanned = 0;
    let (header_len, method, path, headers, framing) = loop {
        // A blank line, ended by CRLF or a bare LF that the parser then
        // refuses.
        let whole = buffer.get(head_scanned..).is_some_and(|tail| {
            memchr::memmem::find(tail, b"\n\r\n").is_some()
                || memchr::memmem::find(tail, b"\n\n").is_some()
        });
        head_scanned = buffer.len().saturating_sub(3);
        if whole || buffer.len() > MAX_HTTP_REQUEST_HEAD_BYTES {
            let parsed = parse_http_request_head_step(&buffer, deadline, cancellation)?;
            check_deadline_and_cancellation(deadline, cancellation)?;
            if let Some(parsed) = parsed {
                break parsed;
            }
            if buffer.len() > MAX_HTTP_REQUEST_HEAD_BYTES {
                return Err(http_message_too_large_error_with_limit(
                    MAX_HTTP_REQUEST_HEAD_BYTES,
                ));
            }
        }
        let Some(chunk) = read_some_with_deadline(stream, 4096, deadline, cancellation)? else {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "stream closed before a complete HTTP request was received",
            ));
        };
        push_http_chunk_with_limit(&mut buffer, &chunk, message_limit)?;
    };

    let mut chunked = ChunkedBodyDecoder::default();
    let body = match framing {
        HttpBodyFraming::ContentLength(content_length) => {
            if header_len.saturating_add(content_length) > message_limit {
                return Err(http_message_too_large_error_with_limit(message_limit));
            }
            while buffer.len() < header_len.saturating_add(content_length) {
                let Some(chunk) = read_some_with_deadline(stream, 4096, deadline, cancellation)?
                else {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "stream closed before the HTTP request body was fully received",
                    ));
                };
                push_http_chunk_with_limit(&mut buffer, &chunk, message_limit)?;
            }
            buffer[header_len..header_len.saturating_add(content_length)].to_vec()
        }
        HttpBodyFraming::Chunked => loop {
            let decoded = decode_chunked_http_body_step(
                &mut chunked,
                &buffer,
                header_len,
                message_limit,
                deadline,
                cancellation,
            )?;
            check_deadline_and_cancellation(deadline, cancellation)?;
            if let Some(body) = decoded {
                break body;
            }
            let Some(chunk) = read_some_with_deadline(stream, 4096, deadline, cancellation)? else {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "stream closed before the chunked HTTP request body was fully received",
                ));
            };
            push_http_chunk_with_limit(&mut buffer, &chunk, message_limit)?;
        },
        HttpBodyFraming::UntilClose => unreachable!("requests always have explicit body framing"),
    };
    Ok((method, path, headers, body))
}

fn read_http_request_from_stream(
    stream: &mut StdTcpStream,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<HttpRequestParts> {
    read_http_request_from_stream_with_limit(stream, deadline, cancellation, MAX_HTTP_MESSAGE_BYTES)
}

fn build_http_request_bytes(
    method: &str,
    url: &Url,
    body: &[u8],
    headers: Vec<(String, String)>,
) -> io::Result<Vec<u8>> {
    validate_http_method(method)?;
    validate_http_headers(&headers)?;
    let mut path = if url.path().is_empty() {
        "/".to_string()
    } else {
        url.path().to_string()
    };
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }

    let default_port = match url.scheme() {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        _ => None,
    };
    let host = match (url.host(), url.port()) {
        (Some(url::Host::Ipv6(host)), Some(port)) if Some(port) != default_port => {
            format!("[{}]:{}", host, port)
        }
        (Some(url::Host::Ipv6(host)), _) => format!("[{}]", host),
        (Some(url::Host::Ipv4(host)), Some(port)) if Some(port) != default_port => {
            format!("{}:{}", host, port)
        }
        (Some(url::Host::Ipv4(host)), _) => host.to_string(),
        (Some(url::Host::Domain(host)), Some(port)) if Some(port) != default_port => {
            format!("{}:{}", host, port)
        }
        (Some(url::Host::Domain(host)), _) => host.to_string(),
        (None, _) => String::new(),
    };

    let mut rendered = format!("{} {} HTTP/1.1\r\n", method, path).into_bytes();
    let mut saw_host = false;
    let mut saw_content_length = false;
    let mut saw_connection = false;
    let framing_error = |message: String| io::Error::new(io::ErrorKind::InvalidInput, message);
    for (name, value) in headers {
        // The request carries its whole body with one `Content-Length`, so
        // a caller's framing headers must agree with it: a second length,
        // a second host, or a transfer coding would let the server read
        // the message differently than it was meant.
        if http_header_name_eq(&name, "Host") {
            if saw_host {
                return Err(framing_error(
                    "an HTTP request cannot carry two `Host` headers".to_string(),
                ));
            }
            saw_host = true;
        } else if http_header_name_eq(&name, "Content-Length") {
            if saw_content_length {
                return Err(framing_error(
                    "an HTTP request cannot carry two `Content-Length` headers".to_string(),
                ));
            }
            if parse_http_content_length_value(&value).ok() != Some(body.len()) {
                return Err(framing_error(format!(
                    "the `Content-Length` header `{value}` does not match the {}-byte body",
                    body.len()
                )));
            }
            saw_content_length = true;
        } else if http_header_name_eq(&name, "Transfer-Encoding") {
            return Err(framing_error(
                "the HTTP client sends the whole body with `Content-Length`; a `Transfer-Encoding` header is not supported".to_string(),
            ));
        } else if http_header_name_eq(&name, "Connection") {
            saw_connection = true;
        }
        rendered.extend_from_slice(name.as_bytes());
        rendered.extend_from_slice(b": ");
        rendered.extend_from_slice(value.as_bytes());
        rendered.extend_from_slice(b"\r\n");
    }
    if !saw_host {
        rendered.extend_from_slice(b"Host: ");
        rendered.extend_from_slice(host.as_bytes());
        rendered.extend_from_slice(b"\r\n");
    }
    if !saw_content_length {
        rendered.extend_from_slice(b"Content-Length: ");
        rendered.extend_from_slice(body.len().to_string().as_bytes());
        rendered.extend_from_slice(b"\r\n");
    }
    if !saw_connection {
        rendered.extend_from_slice(b"Connection: close\r\n");
    }
    rendered.extend_from_slice(b"\r\n");
    rendered.extend_from_slice(body);
    Ok(rendered)
}

fn write_http_response_to_stream(
    stream: &mut StdTcpStream,
    status: i32,
    headers: Vec<(String, String)>,
    body: &[u8],
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<()> {
    let rendered = run_http_step_before(
        || build_http_response_bytes(status, headers, body),
        deadline,
        cancellation,
    )?;
    write_all_with_deadline(stream, &rendered, deadline, cancellation)
}

fn build_http_response_bytes(
    status: i32,
    headers: Vec<(String, String)>,
    body: &[u8],
) -> io::Result<Vec<u8>> {
    validate_http_status_code(status)?;
    validate_http_headers(&headers)?;
    let mut rendered =
        format!("HTTP/1.1 {} {}\r\n", status, http_reason_phrase(status)).into_bytes();
    let mut saw_content_length = false;
    let mut saw_connection = false;
    for (name, value) in headers {
        if http_header_name_eq(&name, "Content-Length") {
            saw_content_length = true;
        } else if http_header_name_eq(&name, "Connection") {
            saw_connection = true;
        }
        rendered.extend_from_slice(name.as_bytes());
        rendered.extend_from_slice(b": ");
        rendered.extend_from_slice(value.as_bytes());
        rendered.extend_from_slice(b"\r\n");
    }
    if !saw_content_length {
        rendered.extend_from_slice(b"Content-Length: ");
        rendered.extend_from_slice(body.len().to_string().as_bytes());
        rendered.extend_from_slice(b"\r\n");
    }
    if !saw_connection {
        rendered.extend_from_slice(b"Connection: close\r\n");
    }
    rendered.extend_from_slice(b"\r\n");
    rendered.extend_from_slice(body);
    Ok(rendered)
}

fn unsupported_websocket_transport_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "unsupported websocket transport",
    )
}

fn websocket_raw_fd(socket: &WebSocketStateKind) -> io::Result<RawIo> {
    match socket {
        WebSocketStateKind::Plain(socket) => Ok(socket.get_ref().as_raw_fd()),
        WebSocketStateKind::MaybeTls(socket) => maybe_tls_stream_raw_fd(socket.get_ref()),
    }
}

fn maybe_tls_stream_raw_fd(stream: &MaybeTlsStream<StdTcpStream>) -> io::Result<RawIo> {
    match stream {
        MaybeTlsStream::Plain(stream) => Ok(stream.as_raw_fd()),
        MaybeTlsStream::Rustls(stream) => Ok(stream.get_ref().as_raw_fd()),
        _ => Err(unsupported_websocket_transport_error()),
    }
}

fn websocket_error_to_io(error: tungstenite::Error) -> io::Error {
    match error {
        tungstenite::Error::Io(error) => error,
        other => io::Error::other(other),
    }
}

trait WebSocketHandshakeStream {
    fn raw_fd(&self) -> io::Result<RawIo>;
}

impl WebSocketHandshakeStream for StdTcpStream {
    fn raw_fd(&self) -> io::Result<RawIo> {
        Ok(self.as_raw_fd())
    }
}

impl WebSocketHandshakeStream for MaybeTlsStream<StdTcpStream> {
    fn raw_fd(&self) -> io::Result<RawIo> {
        maybe_tls_stream_raw_fd(self)
    }
}

fn finish_websocket_handshake<Role>(
    mut mid: tungstenite::handshake::MidHandshake<Role>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Role::FinalResult>
where
    Role: tungstenite::handshake::HandshakeRole + Send + 'static,
    Role::InternalStream: Read + Write + WebSocketHandshakeStream + Send + 'static,
    Role::FinalResult: Send + 'static,
{
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        match run_protocol_step_before(move || Ok(mid.handshake()), deadline, cancellation)? {
            Ok(result) => return Ok(result),
            Err(tungstenite::handshake::HandshakeError::Interrupted(next_mid)) => {
                wait_for_fd_event(
                    next_mid.get_ref().get_ref().raw_fd()?,
                    host_io::POLLIN | host_io::POLLOUT,
                    deadline,
                    cancellation,
                )?;
                mid = next_mid;
            }
            Err(tungstenite::handshake::HandshakeError::Failure(error)) => {
                return Err(websocket_error_to_io(error));
            }
        }
    }
}

fn accept_websocket_stream(
    stream: StdTcpStream,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<WebSocketStateKind> {
    check_deadline_and_cancellation(deadline, cancellation)?;
    stream.set_nonblocking(true)?;
    // As for an outgoing WebSocket: messages are small and go both ways.
    let _ = stream.set_nodelay(true);
    let socket = match run_protocol_step_before(
        move || {
            Ok(websocket_accept_with_config(
                stream,
                Some(websocket_config()),
            ))
        },
        deadline,
        cancellation,
    )? {
        Ok(socket) => socket,
        Err(tungstenite::handshake::HandshakeError::Interrupted(mid)) => {
            finish_websocket_handshake(mid, deadline, cancellation)?
        }
        Err(tungstenite::handshake::HandshakeError::Failure(error)) => {
            return Err(websocket_error_to_io(error));
        }
    };
    Ok(WebSocketStateKind::Plain(Box::new(socket)))
}

fn connect_websocket_stream(
    stream: StdTcpStream,
    request: tungstenite::http::Request<()>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<WebSocketStateKind> {
    check_deadline_and_cancellation(deadline, cancellation)?;
    stream.set_nonblocking(true)?;
    stream.set_nodelay(true)?;
    let (socket, _) = match run_protocol_step_before(
        move || {
            Ok(client_tls_with_config(
                request,
                stream,
                Some(websocket_config()),
                None,
            ))
        },
        deadline,
        cancellation,
    )? {
        Ok(result) => result,
        Err(tungstenite::handshake::HandshakeError::Interrupted(mid)) => {
            finish_websocket_handshake(mid, deadline, cancellation)?
        }
        Err(tungstenite::handshake::HandshakeError::Failure(error)) => {
            return Err(websocket_error_to_io(error));
        }
    };
    Ok(WebSocketStateKind::MaybeTls(Box::new(socket)))
}

fn websocket_set_nonblocking(socket: &mut WebSocketStateKind, enabled: bool) -> io::Result<()> {
    match socket {
        WebSocketStateKind::Plain(socket) => socket.get_mut().set_nonblocking(enabled),
        WebSocketStateKind::MaybeTls(socket) => match socket.get_mut() {
            MaybeTlsStream::Plain(stream) => stream.set_nonblocking(enabled),
            MaybeTlsStream::Rustls(stream) => stream.get_mut().set_nonblocking(enabled),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported websocket transport",
            )),
        },
    }
}

fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .read_buffer_size(128 * 1024)
        .write_buffer_size(128 * 1024)
        .max_write_buffer_size(MAX_WEBSOCKET_WRITE_BUFFER_BYTES)
        .max_message_size(Some(MAX_WEBSOCKET_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_WEBSOCKET_FRAME_BYTES))
        .accept_unmasked_frames(false)
}

fn websocket_client_key() -> io::Result<String> {
    let mut nonce = [0u8; 16];
    getrandom::getrandom(&mut nonce).map_err(io::Error::other)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(nonce))
}

fn websocket_host_header(parsed: &Url) -> io::Result<String> {
    let host = parsed.host_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "websocket URL is missing a host",
        )
    })?;
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    Ok(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

fn websocket_client_request(parsed: &Url) -> io::Result<tungstenite::http::Request<()>> {
    tungstenite::http::Request::builder()
        .method("GET")
        .uri(parsed.as_str())
        .header("Host", websocket_host_header(parsed)?)
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", websocket_client_key()?)
        .body(())
        .map_err(io::Error::other)
}

impl FileValue {
    fn from_std(file: StdFile, buffered: bool) -> Self {
        let handle = Self::unregistered(file, buffered);
        if buffered {
            register_buffered_file(&handle.inner);
        }
        handle
    }

    /// A handle that no other handle's open or global flush reaches, so a
    /// test can watch its buffer while other tests run.
    fn unregistered(file: StdFile, buffered: bool) -> Self {
        let identity = if buffered { file_identity(&file) } else { None };
        Self {
            inner: Arc::new(FileState {
                file: Mutex::new(Some(OpenFile {
                    file,
                    buffered,
                    pending: Vec::new(),
                    read: FileReadBuffer::default(),
                })),
                identity,
            }),
        }
    }

    pub fn open(path: &str) -> io::Result<Self> {
        flush_buffered_files();
        let path = path.to_string();
        run_blocking_io(
            move || StdFile::open(path).map(|file| Self::from_std(file, false)),
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    pub fn create(path: &str) -> io::Result<Self> {
        flush_buffered_files();
        let path = path.to_string();
        run_blocking_io(
            move || StdFile::create(path).map(|file| Self::from_std(file, true)),
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    pub fn append(path: &str) -> io::Result<Self> {
        flush_buffered_files();
        let path = path.to_string();
        run_blocking_io(
            move || {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .map(|file| Self::from_std(file, true))
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    pub fn read_all(&self) -> io::Result<String> {
        flush_other_buffered_files(Some(&self.inner));
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                io_decode_utf8(&open.read_rest("file read_all")?)
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    pub fn read_bytes(&self) -> io::Result<Vec<u8>> {
        flush_other_buffered_files(Some(&self.inner));
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                open.read_rest("file read_bytes")
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    /// The next line when the read buffer holds all of it, and `None` when
    /// the buffer needs more of the file. It never waits, so a caller may
    /// hold the handle's box across it.
    pub fn buffered_line(&self) -> Option<io::Result<Option<String>>> {
        let mut file = try_lock_mutex(&self.inner.file)?;
        let Some(open) = file.as_mut() else {
            return Some(Err(closed_resource_error()));
        };
        open.read.take_line().map(|line| line.map(Some))
    }

    /// The next line of the file without its LF or CRLF, or `None` at the
    /// end of the file. A line the read buffer already holds costs no trip
    /// to the blocking pool.
    pub fn read_line(&self) -> io::Result<Option<String>> {
        if let Some(line) = self.buffered_line() {
            return line;
        }
        flush_other_buffered_files(Some(&self.inner));
        if let Some(mut file) = try_lock_mutex(&self.inner.file) {
            let Some(open) = file.as_mut() else {
                return Err(closed_resource_error());
            };
            while let Some(read) = open.fill_cached(MAX_STREAM_READ_BYTES) {
                if read? == 0 {
                    return open.read.take_last_line();
                }
                if let Some(line) = open.read.take_line() {
                    return line.map(Some);
                }
            }
        }
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                open.read_line()
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    /// The next `max_lines` lines of the file, each without its LF or
    /// CRLF, or the fewer that remain before its end. An empty list means
    /// the end of the file. Lines the read buffer already holds cost no
    /// trip to the blocking pool.
    pub fn read_lines(&self, max_lines: i64) -> io::Result<Value> {
        let max_lines = usize::try_from(max_lines)
            .ok()
            .filter(|count| (1..=MAX_FILE_LINE_BATCH).contains(count))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "file read_lines requires a line count from 1 to {MAX_FILE_LINE_BATCH}"
                    ),
                )
            })?;
        // The blocking pool only fills the read buffer. The lines are
        // built here, on the thread that uses and frees them.
        let mut lines = Vec::new();
        let mut at_end = false;
        loop {
            let Some(mut file) = try_lock_mutex(&self.inner.file) else {
                break;
            };
            let Some(open) = file.as_mut() else {
                return Err(closed_resource_error());
            };
            if open.read.take_lines(&mut lines, max_lines)? {
                return Ok(str_list_value(lines));
            }
            if at_end {
                open.take_last_lines(&mut lines)?;
                return Ok(str_list_value(lines));
            }
            drop(file);
            flush_other_buffered_files(Some(&self.inner));
            if let Some(mut file) = try_lock_mutex(&self.inner.file) {
                let cached = file
                    .as_mut()
                    .and_then(|open| open.fill_cached(MAX_STREAM_READ_BYTES));
                if let Some(read) = cached {
                    at_end = read? == 0;
                    continue;
                }
            }
            let state = self.inner.clone();
            at_end = run_blocking_io(
                move || {
                    let mut file = lock_mutex(&state.file);
                    let Some(open) = file.as_mut() else {
                        return Err(closed_resource_error());
                    };
                    open.flush_pending()?;
                    open.fill_for_lines("file read_lines")
                },
                current_lightweight_task_cancellation().as_ref(),
            )?;
        }
        // Another thread holds the handle, so the whole read waits for it
        // on the blocking pool.
        flush_other_buffered_files(Some(&self.inner));
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                open.read_lines(&mut lines, max_lines)?;
                Ok(str_list_value(lines))
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    /// The next `max_bytes` bytes of the file, or the fewer that remain
    /// before its end, or `None` at the end. A chunk the read buffer
    /// already holds costs no trip to the blocking pool.
    pub fn read_chunk(&self, max_bytes: i64) -> io::Result<Option<Vec<u8>>> {
        let max_bytes = usize::try_from(max_bytes)
            .ok()
            .filter(|count| (1..=MAX_FILESYSTEM_READ_BYTES).contains(count))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "file read_chunk requires a byte count from 1 to {MAX_FILESYSTEM_READ_BYTES}"
                    ),
                )
            })?;
        if let Some(mut file) = try_lock_mutex(&self.inner.file) {
            let Some(open) = file.as_mut() else {
                return Err(closed_resource_error());
            };
            if open.read.unread().len() >= max_bytes {
                let chunk = open.read.unread()[..max_bytes].to_vec();
                open.read.consume(max_bytes);
                return Ok(Some(chunk));
            }
        }
        flush_other_buffered_files(Some(&self.inner));
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                open.read_chunk(max_bytes)
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    pub fn write_all(&self, text: &str) -> io::Result<()> {
        self.write_bytes(text.as_bytes())
    }

    /// Buffers `bytes` when they fit beside the bytes already buffered, or
    /// reports that the file is closed. `None`, with nothing written, when
    /// the bytes do not fit, the file has no buffer, or another writer
    /// holds it. It never waits and never leaves the calling thread, so a
    /// caller may hold a borrow of `bytes` across it.
    pub fn write_buffered(&self, bytes: &[u8]) -> Option<io::Result<()>> {
        let mut file = try_lock_mutex(&self.inner.file)?;
        let Some(open) = file.as_mut() else {
            return Some(Err(closed_resource_error()));
        };
        if open.buffered && open.pending.len() + bytes.len() <= FILE_WRITE_BUFFER_BYTES {
            open.pending.extend_from_slice(bytes);
            return Some(Ok(()));
        }
        None
    }

    /// Buffers `bytes` when they fit beside the bytes already buffered.
    /// Otherwise one trip to the blocking pool writes the buffer out and
    /// then buffers `bytes`, or writes them too when they would fill the
    /// buffer on their own.
    pub fn write_bytes(&self, bytes: &[u8]) -> io::Result<()> {
        if let Some(written) = self.write_buffered(bytes) {
            return written;
        }
        let state = self.inner.clone();
        let bytes = bytes.to_vec();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                if open.buffered && bytes.len() < FILE_WRITE_BUFFER_BYTES {
                    open.pending.extend_from_slice(&bytes);
                    Ok(())
                } else {
                    open.file.write_all(&bytes)
                }
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    /// Hands buffered writes to the operating system. A standard file has
    /// no buffer of its own, so with nothing buffered there is nothing to do.
    pub fn flush(&self) -> io::Result<()> {
        if let Some(file) = try_lock_mutex(&self.inner.file) {
            let Some(open) = file.as_ref() else {
                return Err(closed_resource_error());
            };
            if open.pending.is_empty() {
                return Ok(());
            }
        }
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                open.file.flush()
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    /// Flushes buffered writes, then waits until the host reports the file's
    /// data and metadata durable (`fsync`).
    pub fn sync(&self) -> io::Result<()> {
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                open.flush_pending()?;
                open.file.flush()?;
                open.file.sync_all()
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    /// Moves the file position and returns the new position, counted in
    /// bytes from the start of the file. Buffered writes reach the host
    /// first and bytes read ahead are dropped, so the next read or write
    /// happens at the new position. A move relative to the current
    /// position counts from where the program is, not from how far the
    /// read buffer has read ahead.
    pub fn seek(&self, target: io::SeekFrom) -> io::Result<u64> {
        self.with_open_file(move |open| open.seek(target))
    }

    /// The file position, in bytes from the start of the file, as the
    /// program sees it: buffered writes count and bytes read ahead do not.
    pub fn tell(&self) -> io::Result<u64> {
        self.with_open_file(OpenFile::tell)
    }

    /// Sets the file's length to `size` bytes, cutting it short or
    /// extending it with zero bytes. The file position does not move.
    pub fn truncate(&self, size: i64) -> io::Result<()> {
        let size = u64::try_from(size).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "file truncate requires a size of zero or more",
            )
        })?;
        self.with_open_file(move |open| open.truncate(size))
    }

    /// Runs `operation` on the open file on the blocking pool.
    fn with_open_file<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut OpenFile) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let state = self.inner.clone();
        run_blocking_io(
            move || {
                let mut file = lock_mutex(&state.file);
                let Some(open) = file.as_mut() else {
                    return Err(closed_resource_error());
                };
                operation(open)
            },
            current_lightweight_task_cancellation().as_ref(),
        )
    }

    /// Writes out the buffer and closes the handle. `close` returns no
    /// result, so a failed final write is dropped; a program that must know
    /// calls `flush` or `sync` first. A handle opened for writing closes on
    /// the blocking pool, since writing the buffer and closing it (which may
    /// flush on a network file system) can take as long as the disk does.
    pub fn close(&self) {
        let open = lock_mutex(&self.inner.file).take();
        let Some(mut open) = open else {
            return;
        };
        if !open.buffered {
            return;
        }
        // No cancellation: the handle has to close whatever the task does next.
        let _ = run_blocking_io(
            move || {
                let _ = open.flush_pending();
                drop(open);
                Ok(())
            },
            None,
        );
    }
}

impl ProcessPipeValue {
    #[cfg(unix)]
    fn from_stdin(stdin: StdChildStdin) -> io::Result<Self> {
        set_process_pipe_nonblocking(&stdin, true)?;
        Ok(Self {
            inner: Arc::new(ProcessPipeState {
                pipe: Mutex::new(Some(ProcessPipeKind::Stdin(stdin))),
            }),
        })
    }

    #[cfg(windows)]
    fn from_stdin(stdin: StdChildStdin) -> io::Result<Self> {
        let stdin = crate::pipe_bridge::bridge_writer(stdin)?;
        stdin.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(ProcessPipeState {
                pipe: Mutex::new(Some(ProcessPipeKind::Stdin(stdin))),
            }),
        })
    }

    #[cfg(unix)]
    fn from_stdout(stdout: StdChildStdout) -> io::Result<Self> {
        set_process_pipe_nonblocking(&stdout, true)?;
        Ok(Self {
            inner: Arc::new(ProcessPipeState {
                pipe: Mutex::new(Some(ProcessPipeKind::Stdout(stdout))),
            }),
        })
    }

    #[cfg(windows)]
    fn from_stdout(stdout: StdChildStdout) -> io::Result<Self> {
        let stdout = crate::pipe_bridge::bridge_reader(stdout)?;
        stdout.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(ProcessPipeState {
                pipe: Mutex::new(Some(ProcessPipeKind::Stdout(stdout))),
            }),
        })
    }

    #[cfg(unix)]
    fn from_stderr(stderr: StdChildStderr) -> io::Result<Self> {
        set_process_pipe_nonblocking(&stderr, true)?;
        Ok(Self {
            inner: Arc::new(ProcessPipeState {
                pipe: Mutex::new(Some(ProcessPipeKind::Stderr(stderr))),
            }),
        })
    }

    #[cfg(windows)]
    fn from_stderr(stderr: StdChildStderr) -> io::Result<Self> {
        let stderr = crate::pipe_bridge::bridge_reader(stderr)?;
        stderr.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(ProcessPipeState {
                pipe: Mutex::new(Some(ProcessPipeKind::Stderr(stderr))),
            }),
        })
    }

    pub fn read_all(&self, cancellation: Option<&CancellationContext>) -> io::Result<String> {
        let bytes = self.read_all_bytes(cancellation)?;
        io_decode_utf8(&bytes)
    }

    pub fn read_all_bytes(
        &self,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Vec<u8>> {
        let mut pipe = lock_mutex(&self.inner.pipe);
        let Some(pipe) = pipe.as_mut() else {
            return Err(closed_resource_error());
        };
        let bytes = match pipe {
            ProcessPipeKind::Stdout(stdout) => read_all_with_deadline(stdout, None, cancellation)?,
            ProcessPipeKind::Stderr(stderr) => read_all_with_deadline(stderr, None, cancellation)?,
            ProcessPipeKind::Stdin(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "cannot read from a process stdin pipe",
                ))
            }
        };
        Ok(bytes)
    }

    pub fn read_line(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<String>> {
        let deadline = timeout_deadline(timeout)?;
        let mut pipe = lock_mutex(&self.inner.pipe);
        let Some(pipe) = pipe.as_mut() else {
            return Err(closed_resource_error());
        };
        {
            match pipe {
                ProcessPipeKind::Stdout(stdout) => {
                    read_line_with_deadline(stdout, deadline, cancellation)
                }
                ProcessPipeKind::Stderr(stderr) => {
                    read_line_with_deadline(stderr, deadline, cancellation)
                }
                ProcessPipeKind::Stdin(_) => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "cannot read from a process stdin pipe",
                )),
            }
        }
    }

    pub fn read_bytes(
        &self,
        max_bytes: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<Vec<u8>>> {
        let deadline = timeout_deadline(timeout)?;
        let mut pipe = lock_mutex(&self.inner.pipe);
        let Some(pipe) = pipe.as_mut() else {
            return Err(closed_resource_error());
        };
        {
            match pipe {
                ProcessPipeKind::Stdout(stdout) => {
                    read_some_with_deadline(stdout, max_bytes, deadline, cancellation)
                }
                ProcessPipeKind::Stderr(stderr) => {
                    read_some_with_deadline(stderr, max_bytes, deadline, cancellation)
                }
                ProcessPipeKind::Stdin(_) => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "cannot read from a process stdin pipe",
                )),
            }
        }
    }

    pub fn write_all(
        &self,
        text: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        self.write_bytes(text.as_bytes(), timeout, cancellation)
    }

    pub fn write_bytes(
        &self,
        bytes: &[u8],
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        let deadline = timeout_deadline(timeout)?;
        let mut pipe = lock_mutex(&self.inner.pipe);
        let Some(pipe) = pipe.as_mut() else {
            return Err(closed_resource_error());
        };
        {
            match pipe {
                ProcessPipeKind::Stdin(stdin) => {
                    write_all_with_deadline(stdin, bytes, deadline, cancellation)
                }
                ProcessPipeKind::Stdout(_) | ProcessPipeKind::Stderr(_) => Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "cannot write to a process output pipe",
                )),
            }
        }
    }

    pub fn flush(&self) -> io::Result<()> {
        let mut pipe = lock_mutex(&self.inner.pipe);
        let Some(pipe) = pipe.as_mut() else {
            return Err(closed_resource_error());
        };
        match pipe {
            ProcessPipeKind::Stdin(stdin) => stdin.flush(),
            ProcessPipeKind::Stdout(_) | ProcessPipeKind::Stderr(_) => Ok(()),
        }
    }

    pub fn close(&self) {
        let mut pipe = lock_mutex(&self.inner.pipe);
        *pipe = None;
    }
}

impl ProcessCompletedValue {
    pub fn new(status: Value, stdout: Vec<u8>, stderr: Vec<u8>) -> Self {
        Self {
            inner: Arc::new(ProcessCompletedState {
                status,
                stdout,
                stderr,
            }),
        }
    }

    pub fn status(&self) -> Value {
        self.inner.status.clone()
    }

    pub fn stdout(&self) -> io::Result<String> {
        io_decode_utf8(&self.inner.stdout)
    }

    pub fn stderr(&self) -> io::Result<String> {
        io_decode_utf8(&self.inner.stderr)
    }

    pub fn stdout_bytes(&self) -> Vec<u8> {
        self.inner.stdout.clone()
    }

    pub fn stderr_bytes(&self) -> Vec<u8> {
        self.inner.stderr.clone()
    }

    pub fn success(&self) -> bool {
        matches!(
            &self.inner.status,
            Value::EnumVariant(EnumVariantValue {
                enum_name,
                variant_name,
                payloads,
            }) if matches!(enum_name.as_str(), "ExitStatus" | "process.ExitStatus")
                && variant_name == "Exited"
                && matches!(payloads.values(), [Value::Int(code)] if code.as_i128() == Some(0))
        )
    }

    pub fn check(&self) -> std::result::Result<(), Value> {
        if self.success() {
            Ok(())
        } else {
            Err(process_error_other(format!(
                "process exited with {}",
                self.status().render()
            )))
        }
    }
}

fn supervisor_restart_schedule_with<F>(
    name: &str,
    restart_count: i32,
    now: Instant,
    backoff: StdDuration,
    checked_add: F,
) -> SupervisorRestartSchedule
where
    F: FnOnce(Instant, StdDuration) -> Option<Instant>,
{
    match checked_deadline_after_with(now, backoff, "supervisor restart backoff", checked_add) {
        Ok(deadline) => SupervisorRestartSchedule::Deadline(deadline),
        Err(error) => SupervisorRestartSchedule::Failed(process_supervisor_event_failed(
            name.to_string(),
            process_error_io(error),
            IntegerValue::from_signed(i128::from(restart_count)),
        )),
    }
}

fn supervisor_restart_schedule(
    name: &str,
    restart_count: i32,
    now: Instant,
    backoff: StdDuration,
) -> SupervisorRestartSchedule {
    supervisor_restart_schedule_with(name, restart_count, now, backoff, host_deadline_after)
}

impl ProcessSupervisorValue {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(ProcessSupervisorState {
                services: Mutex::new(BTreeMap::new()),
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        name: String,
        command: Vec<String>,
        cwd: Option<String>,
        env: Vec<(String, String)>,
        stdin: ProcessStdioConfig,
        stdout: ProcessStdioConfig,
        stderr: ProcessStdioConfig,
        restart: ProcessRestartPolicy,
        backoff: StdDuration,
        max_restarts: Option<i32>,
        group: bool,
    ) -> std::result::Result<(), Value> {
        if command.is_empty() {
            return Err(process_error_no_command());
        }
        if !matches!(restart, ProcessRestartPolicy::Never)
            && backoff < MIN_SUPERVISOR_RESTART_BACKOFF
        {
            return Err(process_error_io(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "supervisor restart backoff must be at least {:?} when restart is enabled",
                    MIN_SUPERVISOR_RESTART_BACKOFF
                ),
            )));
        }

        {
            let services = lock_mutex(&self.inner.services);
            if services.contains_key(&name) {
                return Err(process_error_other(format!(
                    "supervisor already manages a child named `{}`",
                    name
                )));
            }
        }

        let child = ProcessChildValue::spawn(
            command.clone(),
            cwd.clone(),
            env.clone(),
            stdin,
            stdout,
            stderr,
            group,
        )
        .map_err(|error| process_error_spawn(error.to_string()))?;

        let mut services = lock_mutex(&self.inner.services);
        if services.contains_key(&name) {
            drop(services);
            child.close();
            return Err(process_error_other(format!(
                "supervisor already manages a child named `{}`",
                name
            )));
        }
        services.insert(
            name,
            ProcessSupervisorEntry {
                spec: Arc::new(ProcessSupervisorSpec {
                    command,
                    cwd,
                    env,
                    stdin,
                    stdout,
                    stderr,
                    restart,
                    backoff,
                    max_restarts,
                    group,
                }),
                child: Some(child),
                restart_count: 0,
                pending_restart_status: None,
                next_restart_at: None,
            },
        );
        Ok(())
    }

    pub fn wait(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> ProcessSupervisorWaitStatus {
        self.wait_result(timeout, cancellation)
            .unwrap_or_else(|error| {
                ProcessSupervisorWaitStatus::Event(process_supervisor_event_failed(
                    "<supervisor>".to_string(),
                    error,
                    IntegerValue::from_signed(0),
                ))
            })
    }

    fn wait_result(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> std::result::Result<ProcessSupervisorWaitStatus, Value> {
        let deadline = timeout_deadline(timeout).map_err(process_error_io)?;
        loop {
            match self.try_collect_event() {
                Ok(Some(event)) => return Ok(ProcessSupervisorWaitStatus::Event(event)),
                Ok(None) => {}
                Err(error) => return Err(error),
            }

            if self.is_empty() {
                return Ok(ProcessSupervisorWaitStatus::TimedOut);
            }
            if cancellation.is_some_and(CancellationContext::is_cancelled) {
                return Ok(ProcessSupervisorWaitStatus::Cancelled);
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Ok(ProcessSupervisorWaitStatus::TimedOut);
            }

            if let Err(error) =
                sleep_with_runtime_scheduler(StdDuration::from_millis(5), cancellation)
            {
                return Err(process_error_io(error));
            }
        }
    }

    pub fn wait_or_none(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> std::result::Result<Option<Value>, Value> {
        match self.wait_result(timeout, cancellation)? {
            ProcessSupervisorWaitStatus::Event(event) => Ok(Some(event)),
            ProcessSupervisorWaitStatus::TimedOut => Ok(None),
            ProcessSupervisorWaitStatus::Cancelled => Err(process_error_cancelled()),
        }
    }

    pub fn stop(&self) -> std::result::Result<(), Value> {
        let drained: Vec<ProcessChildValue> = {
            let mut services = lock_mutex(&self.inner.services);
            std::mem::take(&mut *services)
                .into_values()
                .filter_map(|entry| entry.child)
                .collect::<Vec<_>>()
        };
        for child in drained {
            child.close();
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        lock_mutex(&self.inner.services).is_empty()
    }

    pub fn close(&self) {
        let _ = self.stop();
    }

    fn try_collect_event(&self) -> std::result::Result<Option<Value>, Value> {
        let now = Instant::now();
        let names = {
            let services = lock_mutex(&self.inner.services);
            services.keys().cloned().collect::<Vec<_>>()
        };

        for name in names {
            enum Action {
                None,
                Emit(Value),
                RemoveAndEmit(Value),
            }

            let action = {
                let mut services = lock_mutex(&self.inner.services);
                let Some(entry) = services.get_mut(&name) else {
                    continue;
                };

                if let Some(child) = entry.child.clone() {
                    match child.try_wait_once() {
                        Ok(Some(status)) => {
                            if should_restart_process(
                                entry.spec.restart,
                                &status,
                                entry.restart_count,
                                entry.spec.max_restarts,
                            ) {
                                entry.restart_count += 1;
                                match supervisor_restart_schedule(
                                    &name,
                                    entry.restart_count,
                                    now,
                                    entry.spec.backoff,
                                ) {
                                    SupervisorRestartSchedule::Deadline(deadline) => {
                                        entry.child = None;
                                        entry.pending_restart_status = Some(status);
                                        entry.next_restart_at = Some(deadline);
                                        Action::None
                                    }
                                    SupervisorRestartSchedule::Failed(event) => {
                                        Action::RemoveAndEmit(event)
                                    }
                                }
                            } else {
                                Action::RemoveAndEmit(process_supervisor_event_exited(
                                    name.clone(),
                                    status,
                                    IntegerValue::from_signed(entry.restart_count as i128),
                                ))
                            }
                        }
                        Ok(None) => Action::None,
                        Err(error) => Action::RemoveAndEmit(process_supervisor_event_failed(
                            name.clone(),
                            process_error_io(error),
                            IntegerValue::from_signed(entry.restart_count as i128),
                        )),
                    }
                } else if let (Some(status), Some(next_restart_at)) =
                    (entry.pending_restart_status, entry.next_restart_at)
                {
                    if next_restart_at <= now {
                        // Claim this restart before releasing the lock. A second
                        // waiter skips the entry until we publish the new child.
                        entry.next_restart_at = None;
                        let spec = entry.spec.clone();
                        drop(services);
                        let started = ProcessChildValue::spawn(
                            spec.command.clone(),
                            spec.cwd.clone(),
                            spec.env.clone(),
                            spec.stdin,
                            spec.stdout,
                            spec.stderr,
                            spec.group,
                        );
                        let mut services = lock_mutex(&self.inner.services);
                        let Some(entry) = services
                            .get_mut(&name)
                            .filter(|entry| Arc::ptr_eq(&entry.spec, &spec))
                        else {
                            // A stop removed this registration. A new service
                            // with the same name must never inherit its child.
                            drop(services);
                            if let Ok(child) = started {
                                child.close();
                            }
                            continue;
                        };
                        match started {
                            Ok(restarted_child) => {
                                entry.child = Some(restarted_child);
                                entry.pending_restart_status = None;
                                Action::Emit(process_supervisor_event_restarted(
                                    name.clone(),
                                    status,
                                    IntegerValue::from_signed(entry.restart_count as i128),
                                ))
                            }
                            Err(error) => {
                                let count = entry.restart_count;
                                services.remove(&name);
                                Action::Emit(process_supervisor_event_failed(
                                    name.clone(),
                                    process_error_spawn(error.to_string()),
                                    IntegerValue::from_signed(count as i128),
                                ))
                            }
                        }
                    } else {
                        Action::None
                    }
                } else {
                    Action::None
                }
            };

            match action {
                Action::None => {}
                Action::Emit(event) => return Ok(Some(event)),
                Action::RemoveAndEmit(event) => {
                    lock_mutex(&self.inner.services).remove(&name);
                    return Ok(Some(event));
                }
            }
        }

        Ok(None)
    }
}

#[cfg(test)]
thread_local! {
    static BEFORE_PROCESS_START: RefCell<Option<Box<dyn FnOnce() + Send>>> =
        const { RefCell::new(None) };
}

impl ProcessChildValue {
    pub fn spawn(
        command: Vec<String>,
        cwd: Option<String>,
        env: Vec<(String, String)>,
        stdin: ProcessStdioConfig,
        stdout: ProcessStdioConfig,
        stderr: ProcessStdioConfig,
        group: bool,
    ) -> io::Result<Self> {
        let Some(program) = command.first().cloned() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "process.start(...) requires at least one command element",
            ));
        };
        // The child may read files this program wrote.
        flush_buffered_files();
        let mut builder = StdCommand::new(program);
        builder.args(command.iter().skip(1));
        if let Some(cwd) = cwd {
            builder.current_dir(cwd);
        }
        for (key, value) in env {
            builder.env(key, value);
        }
        builder.stdin(stdin.as_stdio());
        builder.stdout(stdout.as_stdio());
        builder.stderr(stderr.as_stdio());
        #[cfg(unix)]
        if group {
            // SAFETY: This runs in the child just before exec. It only calls the
            // async-signal-safe `setpgid(0, 0)` to place the child in its own
            // process group.
            unsafe {
                builder.pre_exec(|| {
                    if libc::setpgid(0, 0) < 0 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                });
            }
        }
        // The child starts suspended, so it cannot start a process of its
        // own before it has joined the job.
        #[cfg(windows)]
        if group {
            use std::os::windows::process::CommandExt;
            builder.creation_flags(crate::windows_process::CREATE_SUSPENDED);
        }
        #[cfg(test)]
        let hook = BEFORE_PROCESS_START.take();
        // Wait for the handle even if cancellation arrives during launch.
        // Dropping a successful spawn result would leave an unowned child.
        run_blocking_io(
            move || {
                #[cfg(test)]
                if let Some(hook) = hook {
                    hook();
                }
                Self::start_child(builder, group)
            },
            None,
        )
    }

    fn start_child(mut builder: StdCommand, group: bool) -> io::Result<Self> {
        let mut child = builder.spawn()?;
        #[cfg(unix)]
        let process_group = group.then(|| ProcessGroup(child.id() as i32));
        #[cfg(windows)]
        let process_group = if group {
            let joined = crate::windows_process::JobGroup::create().and_then(|job| {
                job.assign(&child)?;
                crate::windows_process::resume(&child)?;
                Ok(job)
            });
            match joined {
                Ok(job) => Some(ProcessGroup(job)),
                Err(error) => {
                    // A child left suspended would never run or exit.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error);
                }
            }
        } else {
            None
        };
        let stdin = child
            .stdin
            .take()
            .map(ProcessPipeValue::from_stdin)
            .transpose()?;
        let stdout = child
            .stdout
            .take()
            .map(ProcessPipeValue::from_stdout)
            .transpose()?;
        let stderr = child
            .stderr
            .take()
            .map(ProcessPipeValue::from_stderr)
            .transpose()?;
        Ok(Self {
            inner: Arc::new(ProcessChildState {
                child: Mutex::new(Some(child)),
                waited: Mutex::new(None),
                process_group,
                stdin,
                stdout,
                stderr,
            }),
        })
    }

    pub fn stdin(&self) -> Option<ProcessPipeValue> {
        self.inner.stdin.clone()
    }

    pub fn stdout(&self) -> Option<ProcessPipeValue> {
        self.inner.stdout.clone()
    }

    pub fn stderr(&self) -> Option<ProcessPipeValue> {
        self.inner.stderr.clone()
    }

    pub fn wait(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> ProcessChildWaitStatus {
        if let Some(status) = *lock_mutex(&self.inner.waited) {
            return ProcessChildWaitStatus::Exited(status);
        }
        let deadline = match timeout_deadline(timeout) {
            Ok(deadline) => deadline,
            Err(error) => return ProcessChildWaitStatus::Failed(error),
        };
        loop {
            match self.try_wait_once() {
                Ok(Some(status)) => return ProcessChildWaitStatus::Exited(status),
                Ok(None) => {}
                Err(error) => return ProcessChildWaitStatus::Failed(error),
            }
            if cancellation.is_some_and(CancellationContext::is_cancelled) {
                return ProcessChildWaitStatus::Cancelled;
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return ProcessChildWaitStatus::TimedOut;
            }
            if let Err(error) =
                sleep_with_runtime_scheduler(StdDuration::from_millis(5), cancellation)
            {
                return ProcessChildWaitStatus::Failed(error);
            }
        }
    }

    pub fn wait_or_none(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> std::result::Result<Option<StdExitStatus>, Value> {
        match self.wait(timeout, cancellation) {
            ProcessChildWaitStatus::Exited(status) => Ok(Some(status)),
            ProcessChildWaitStatus::TimedOut => Ok(None),
            ProcessChildWaitStatus::Cancelled => Err(process_error_cancelled()),
            ProcessChildWaitStatus::Failed(error) => Err(process_error_io(error)),
        }
    }

    pub fn wait_ok(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> std::result::Result<StdExitStatus, Value> {
        match self.wait(timeout, cancellation) {
            ProcessChildWaitStatus::Exited(status) if status.success() => Ok(status),
            ProcessChildWaitStatus::Exited(status) => Err(process_error_other(format!(
                "process exited with {}",
                process_exit_status(status).render()
            ))),
            ProcessChildWaitStatus::TimedOut => Err(process_error_timed_out()),
            ProcessChildWaitStatus::Cancelled => Err(process_error_cancelled()),
            ProcessChildWaitStatus::Failed(error) => Err(process_error_io(error)),
        }
    }

    fn try_wait_once(&self) -> io::Result<Option<StdExitStatus>> {
        if let Some(status) = *lock_mutex(&self.inner.waited) {
            return Ok(Some(status));
        }
        let mut child_slot = lock_mutex(&self.inner.child);
        let Some(child) = child_slot.as_mut() else {
            return Ok(*lock_mutex(&self.inner.waited));
        };
        match child.try_wait()? {
            Some(status) => {
                *lock_mutex(&self.inner.waited) = Some(status);
                *child_slot = None;
                Ok(Some(status))
            }
            None => Ok(None),
        }
    }

    pub fn kill(&self) -> io::Result<()> {
        if let Some(process_group) = &self.inner.process_group {
            return process_group.kill();
        }
        let mut child = lock_mutex(&self.inner.child);
        let Some(child) = child.as_mut() else {
            return Ok(());
        };
        child.kill()
    }

    pub fn terminate(&self) -> io::Result<()> {
        if let Some(process_group) = &self.inner.process_group {
            return process_group.terminate();
        }
        let mut child = lock_mutex(&self.inner.child);
        let Some(child) = child.as_mut() else {
            return Ok(());
        };
        #[cfg(unix)]
        {
            if unsafe { libc::kill(child.id() as i32, libc::SIGTERM) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
        // Windows has no request a process can decline, so asking it to
        // end is the same as ending it.
        #[cfg(windows)]
        {
            child.kill()
        }
    }

    pub fn close(&self) {
        let _ = self.terminate();
        let wait_timed_out = matches!(
            self.wait(
                Some(StdDuration::from_millis(100)),
                current_lightweight_task_cancellation().as_ref(),
            ),
            ProcessChildWaitStatus::TimedOut
        );
        let group_wait_timed_out = if wait_timed_out {
            true
        } else {
            !self.wait_for_process_group_exit(
                Some(StdDuration::from_millis(100)),
                current_lightweight_task_cancellation().as_ref(),
            )
        };
        if wait_timed_out || group_wait_timed_out {
            let _ = self.kill();
            let _ = self.wait(
                Some(StdDuration::from_millis(100)),
                current_lightweight_task_cancellation().as_ref(),
            );
            let _ = self.wait_for_process_group_exit(
                Some(StdDuration::from_millis(100)),
                current_lightweight_task_cancellation().as_ref(),
            );
        }
        if let Some(stdin) = &self.inner.stdin {
            stdin.close();
        }
        if let Some(stdout) = &self.inner.stdout {
            stdout.close();
        }
        if let Some(stderr) = &self.inner.stderr {
            stderr.close();
        }
    }

    fn wait_for_process_group_exit(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> bool {
        let Some(process_group) = &self.inner.process_group else {
            return true;
        };
        let deadline = match deadline_from_timeout_labeled(timeout, "process group cleanup timeout")
        {
            Ok(deadline) => deadline,
            Err(_) => return false,
        };
        loop {
            if !process_group.alive() {
                return true;
            }
            if cancellation.is_some_and(CancellationContext::is_cancelled) {
                return false;
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return false;
            }
            if sleep_with_runtime_scheduler(StdDuration::from_millis(5), cancellation).is_err() {
                return false;
            }
        }
    }
}

/// A child started as the head of its own group, with every process it
/// starts: a process group on Unix, a job object on Windows.
#[cfg(unix)]
struct ProcessGroup(i32);
#[cfg(windows)]
struct ProcessGroup(crate::windows_process::JobGroup);

#[cfg(unix)]
impl ProcessGroup {
    fn signal(&self, signal: libc::c_int) -> io::Result<()> {
        if unsafe { libc::kill(-self.0, signal) } < 0 {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ESRCH) => Ok(()),
                _ => Err(error),
            }
        } else {
            Ok(())
        }
    }

    /// Ends every process of the group at once.
    fn kill(&self) -> io::Result<()> {
        self.signal(libc::SIGKILL)
    }

    /// Asks every process of the group to end.
    fn terminate(&self) -> io::Result<()> {
        self.signal(libc::SIGTERM)
    }

    fn alive(&self) -> bool {
        if unsafe { libc::kill(-self.0, 0) } == 0 {
            true
        } else {
            io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        }
    }
}

#[cfg(windows)]
impl ProcessGroup {
    /// Ends every process of the group at once.
    fn kill(&self) -> io::Result<()> {
        self.0.terminate()
    }

    /// Windows has no request a process can decline, so asking the group
    /// to end is the same as ending it.
    fn terminate(&self) -> io::Result<()> {
        self.0.terminate()
    }

    fn alive(&self) -> bool {
        self.0.alive()
    }
}

fn should_restart_process(
    policy: ProcessRestartPolicy,
    status: &StdExitStatus,
    restart_count: i32,
    max_restarts: Option<i32>,
) -> bool {
    let allowed_by_policy = match policy {
        ProcessRestartPolicy::Never => false,
        ProcessRestartPolicy::OnFailure => !status.success(),
        ProcessRestartPolicy::Always => true,
    };
    if !allowed_by_policy {
        return false;
    }
    max_restarts.is_none_or(|max_restarts| restart_count < max_restarts)
}

impl TcpListenerValue {
    fn from_std(listener: StdTcpListener) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(TcpListenerState {
                listener: Mutex::new(Some(listener)),
            }),
        })
    }

    pub fn bind(address: &str) -> io::Result<Self> {
        let address = address.to_string();
        let listener = run_blocking_io_with_deadline(
            move || StdTcpListener::bind(address),
            None,
            current_lightweight_task_cancellation().as_ref(),
        )?;
        Self::from_std(listener)
    }

    pub fn accept(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<TcpStreamValue> {
        let deadline = deadline_from_timeout(timeout)?;
        loop {
            // The lock is not held across the wait (see `WaitHandle`).
            let waiter = {
                let mut listener = lock_mutex(&self.inner.listener);
                let Some(listener) = listener.as_mut() else {
                    return Err(closed_resource_error());
                };
                match listener.accept() {
                    Ok((stream, _)) => return TcpStreamValue::from_std(stream),
                    Err(error) if is_would_block_or_timed_out(&error) => listener.wait_handle()?,
                    Err(error) if is_transient_accept_error(&error) => continue,
                    Err(error) => return Err(error),
                }
            };
            wait_for_fd_event(waiter.as_raw_fd(), host_io::POLLIN, deadline, cancellation)?;
        }
    }

    pub fn local_addr(&self) -> io::Result<String> {
        let mut listener = lock_mutex(&self.inner.listener);
        let Some(listener) = listener.as_mut() else {
            return Err(closed_resource_error());
        };
        Ok(listener.local_addr()?.to_string())
    }

    pub fn close(&self) {
        let mut listener = lock_mutex(&self.inner.listener);
        *listener = None;
    }
}

fn resolve_socket_addresses_before(
    address: &str,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Vec<SocketAddr>> {
    let pool = match blocking_io_pool() {
        Ok(pool) => pool,
        Err(error) => raise_blocking_io_pool_startup_failure(error),
    };
    resolve_socket_addresses_before_on_pool_with(address, deadline, cancellation, pool, |address| {
        address
            .to_socket_addrs()
            .map(|addresses| addresses.collect())
    })
}

fn resolve_socket_addresses_before_on_pool_with<F>(
    address: &str,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
    pool: &Arc<BlockingIoPool>,
    resolver: F,
) -> io::Result<Vec<SocketAddr>>
where
    F: FnOnce(String) -> io::Result<Vec<SocketAddr>> + Send + 'static,
{
    let address = address.to_string();
    run_blocking_io_with_deadline_on_pool(move || resolver(address), deadline, cancellation, pool)
}

fn connect_resolved_tcp_candidates_with_clock<T, N, C>(
    address: &str,
    addresses: Vec<SocketAddr>,
    deadline: Option<Instant>,
    mut now: N,
    mut connect: C,
) -> io::Result<T>
where
    N: FnMut() -> Instant,
    C: FnMut(SocketAddr, Option<StdDuration>) -> io::Result<T>,
{
    if addresses.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("`{address}` did not resolve to any socket addresses"),
        ));
    }

    // Each candidate gets an equal share of the time that remains, so one
    // slow candidate cannot use the whole budget. Windows takes about two
    // seconds to refuse a loopback address nothing listens on, which is the
    // first candidate of `localhost` when a server listens on IPv4 only.
    let mut last_error = None;
    let mut candidates_left = u32::try_from(addresses.len()).unwrap_or(u32::MAX);
    for candidate in addresses {
        let candidate_timeout = match deadline {
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(now());
                if remaining.is_zero() {
                    return Err(timeout_resource_error());
                }
                Some((remaining / candidates_left).max(StdDuration::from_nanos(1)))
            }
            None => None,
        };
        candidates_left = candidates_left.saturating_sub(1).max(1);
        match connect(candidate, candidate_timeout) {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
        if deadline.is_some_and(|deadline| now() >= deadline) {
            return Err(timeout_resource_error());
        }
    }

    Err(last_error.unwrap_or_else(|| io::Error::other("failed to connect to any socket address")))
}

impl TcpStreamValue {
    fn from_std(stream: StdTcpStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(TcpStreamState {
                stream: Mutex::new(Some(stream)),
                read_ahead: Mutex::new(ReadAheadBuffer::default()),
            }),
        })
    }

    pub fn connect(
        address: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Self> {
        Self::connect_before(address, deadline_from_timeout(timeout)?, cancellation)
    }

    fn connect_before(
        address: &str,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Self> {
        if let Ok(candidate) = address.parse::<SocketAddr>() {
            return Self::connect_address_before(candidate, deadline, cancellation);
        }
        Self::connect_with_deadline_and_operations(
            address,
            deadline,
            cancellation,
            |address| {
                address
                    .to_socket_addrs()
                    .map(|addresses| addresses.collect())
            },
            |candidate, timeout| match timeout {
                Some(timeout) => StdTcpStream::connect_timeout(&candidate, timeout),
                None => StdTcpStream::connect(candidate),
            },
        )
    }

    /// Connects to a literal socket address without the blocking-I/O pool:
    /// the connect starts nonblocking and the task waits on the reactor for
    /// it to finish. Names still resolve and connect on the pool.
    fn connect_address_before(
        address: SocketAddr,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Self> {
        check_deadline_and_cancellation(deadline, cancellation)?;
        let stream = mio::net::TcpStream::connect(address)?;
        loop {
            #[cfg(unix)]
            let handle = stream.as_raw_fd();
            #[cfg(windows)]
            let handle = std::os::windows::io::AsRawSocket::as_raw_socket(&stream);
            wait_for_fd_event(handle, host_io::POLLOUT, deadline, cancellation)?;
            if let Some(error) = stream.take_error()? {
                return Err(error);
            }
            // A wake before the connect finishes leaves the socket without
            // a peer; wait again.
            if stream.peer_addr().is_ok() {
                break;
            }
        }
        // SAFETY: the handle comes from the only owner of the socket.
        #[cfg(unix)]
        let stream = unsafe {
            use std::os::fd::{FromRawFd, IntoRawFd};
            StdTcpStream::from_raw_fd(stream.into_raw_fd())
        };
        // SAFETY: the handle comes from the only owner of the socket.
        #[cfg(windows)]
        let stream = unsafe {
            use std::os::windows::io::{FromRawSocket, IntoRawSocket};
            StdTcpStream::from_raw_socket(stream.into_raw_socket())
        };
        Self::from_std(stream)
    }

    #[cfg(test)]
    fn connect_with_operations<R, C>(
        address: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
        resolve: R,
        connect: C,
    ) -> io::Result<Self>
    where
        R: FnOnce(String) -> io::Result<Vec<SocketAddr>> + Send + 'static,
        C: FnMut(SocketAddr, Option<StdDuration>) -> io::Result<StdTcpStream> + Send + 'static,
    {
        Self::connect_with_deadline_and_operations(
            address,
            deadline_from_timeout(timeout)?,
            cancellation,
            resolve,
            connect,
        )
    }

    #[cfg(test)]
    fn connect_with_operations_on_pool<R, C>(
        address: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
        pool: &Arc<BlockingIoPool>,
        resolve: R,
        connect: C,
    ) -> io::Result<Self>
    where
        R: FnOnce(String) -> io::Result<Vec<SocketAddr>> + Send + 'static,
        C: FnMut(SocketAddr, Option<StdDuration>) -> io::Result<StdTcpStream> + Send + 'static,
    {
        Self::connect_with_deadline_and_operations_on_pool(
            address,
            deadline_from_timeout(timeout)?,
            cancellation,
            pool,
            resolve,
            connect,
        )
    }

    fn connect_with_deadline_and_operations<R, C>(
        address: &str,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
        resolve: R,
        connect: C,
    ) -> io::Result<Self>
    where
        R: FnOnce(String) -> io::Result<Vec<SocketAddr>> + Send + 'static,
        C: FnMut(SocketAddr, Option<StdDuration>) -> io::Result<StdTcpStream> + Send + 'static,
    {
        let pool = match blocking_io_pool() {
            Ok(pool) => pool,
            Err(error) => raise_blocking_io_pool_startup_failure(error),
        };
        Self::connect_with_deadline_and_operations_on_pool(
            address,
            deadline,
            cancellation,
            pool,
            resolve,
            connect,
        )
    }

    fn connect_with_deadline_and_operations_on_pool<R, C>(
        address: &str,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
        pool: &Arc<BlockingIoPool>,
        resolve: R,
        connect: C,
    ) -> io::Result<Self>
    where
        R: FnOnce(String) -> io::Result<Vec<SocketAddr>> + Send + 'static,
        C: FnMut(SocketAddr, Option<StdDuration>) -> io::Result<StdTcpStream> + Send + 'static,
    {
        let address = address.to_string();
        let stream = run_blocking_io_with_deadline_on_pool(
            move || {
                let addresses = resolve(address.clone())?;
                connect_resolved_tcp_candidates_with_clock(
                    &address,
                    addresses,
                    deadline,
                    Instant::now,
                    connect,
                )
            },
            deadline,
            cancellation,
            pool,
        )?;
        Self::from_std(stream)
    }

    pub fn read_all(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<String> {
        io_decode_utf8(&self.read_bytes_all(timeout, cancellation)?)
    }

    pub fn read_bytes_all(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Vec<u8>> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        {
            let mut pending = lock_mutex(&self.inner.read_ahead);
            let mut stream = ReadAhead {
                stream,
                pending: &mut pending.bytes,
            };
            read_all_with_deadline(&mut stream, deadline_from_timeout(timeout)?, cancellation)
        }
    }

    pub fn read_line(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<String>> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        let mut pending = lock_mutex(&self.inner.read_ahead);
        read_line_with_read_ahead(
            stream,
            &mut pending,
            deadline_from_timeout(timeout)?,
            cancellation,
        )
    }

    pub fn read_bytes(
        &self,
        max_bytes: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<Vec<u8>>> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        let mut pending = lock_mutex(&self.inner.read_ahead);
        read_some_with_deadline(
            &mut ReadAhead {
                stream,
                pending: &mut pending.bytes,
            },
            max_bytes,
            deadline_from_timeout(timeout)?,
            cancellation,
        )
    }

    pub fn read_exact(
        &self,
        count: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Vec<u8>> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        let mut pending = lock_mutex(&self.inner.read_ahead);
        read_exact_with_deadline(
            &mut ReadAhead {
                stream,
                pending: &mut pending.bytes,
            },
            count,
            deadline_from_timeout(timeout)?,
            cancellation,
        )
    }

    pub fn write_all(
        &self,
        text: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        self.write_bytes(text.as_bytes(), timeout, cancellation)
    }

    pub fn write_bytes(
        &self,
        bytes: &[u8],
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        {
            write_all_with_deadline(stream, bytes, deadline_from_timeout(timeout)?, cancellation)
        }
    }

    pub fn flush(&self) -> io::Result<()> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        stream.flush()
    }

    pub fn local_addr(&self) -> io::Result<String> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        Ok(stream.local_addr()?.to_string())
    }

    pub fn peer_addr(&self) -> io::Result<String> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        Ok(stream.peer_addr()?.to_string())
    }

    pub fn close(&self) {
        let mut stream = lock_mutex(&self.inner.stream);
        if let Some(stream) = stream.take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        lock_mutex(&self.inner.read_ahead).bytes.clear();
    }

    pub fn shutdown_read(&self) -> io::Result<()> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        stream.shutdown(Shutdown::Read)
    }

    pub fn shutdown_write(&self) -> io::Result<()> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        stream.shutdown(Shutdown::Write)
    }

    pub fn shutdown_both(&self) -> io::Result<()> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        stream.shutdown(Shutdown::Both)
    }

    /// Turns Nagle's algorithm off (`true`) or on (`false`).
    pub fn set_nodelay(&self, enabled: bool) -> io::Result<()> {
        let stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_ref() else {
            return Err(closed_resource_error());
        };
        stream.set_nodelay(enabled)
    }
}

impl UdpDatagramValue {
    pub fn address(&self) -> String {
        self.address.clone()
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.data.clone()
    }

    pub fn text(&self) -> io::Result<String> {
        io_decode_utf8(&self.data)
    }
}

impl UdpSocketValue {
    fn from_std(socket: StdUdpSocket) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(UdpSocketState {
                socket: Mutex::new(Some(socket)),
            }),
        })
    }

    pub fn bind(address: &str) -> io::Result<Self> {
        let address = address.to_string();
        let socket = run_blocking_io_with_deadline(
            move || StdUdpSocket::bind(address),
            None,
            current_lightweight_task_cancellation().as_ref(),
        )?;
        Self::from_std(socket)
    }

    pub fn send_to_text(
        &self,
        address: &str,
        text: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        self.send_to_bytes(address, text.as_bytes(), timeout, cancellation)
    }

    pub fn send_to_bytes(
        &self,
        address: &str,
        bytes: &[u8],
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        let deadline = deadline_from_timeout(timeout)?;
        let addresses = resolve_socket_addresses_before(address, deadline, cancellation)?;
        let target = addresses.into_iter().next().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("`{address}` did not resolve to any socket addresses"),
            )
        })?;
        loop {
            let waiter = {
                let mut socket = lock_mutex(&self.inner.socket);
                let Some(socket) = socket.as_mut() else {
                    return Err(closed_resource_error());
                };
                match socket.send_to(bytes, target) {
                    Ok(_) => return Ok(()),
                    Err(error) if is_retryable_network_error(&error) => socket.wait_handle()?,
                    Err(error) => return Err(normalize_udp_send_error(error)),
                }
            };
            wait_for_fd_event(waiter.as_raw_fd(), host_io::POLLOUT, deadline, cancellation)?;
        }
    }

    pub fn recv(
        &self,
        max_bytes: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<Vec<u8>>> {
        if lock_mutex(&self.inner.socket).is_none() {
            return Err(closed_resource_error());
        }
        let deadline = deadline_from_timeout(timeout)?;
        let mut buffer = vec![0u8; validate_udp_datagram_limit(max_bytes)?];
        loop {
            let waiter = {
                let mut socket = lock_mutex(&self.inner.socket);
                let Some(socket) = socket.as_mut() else {
                    return Err(closed_resource_error());
                };
                match socket.recv(&mut buffer) {
                    Ok(0) => return Ok(None),
                    Ok(bytes) => {
                        buffer.truncate(bytes);
                        return Ok(Some(buffer));
                    }
                    Err(error) if is_retryable_network_error(&error) => socket.wait_handle()?,
                    Err(error) => return Err(error),
                }
            };
            match wait_for_fd_event(waiter.as_raw_fd(), host_io::POLLIN, deadline, cancellation) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::TimedOut => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }

    pub fn recv_from(
        &self,
        max_bytes: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<UdpDatagramValue>> {
        if lock_mutex(&self.inner.socket).is_none() {
            return Err(closed_resource_error());
        }
        let deadline = deadline_from_timeout(timeout)?;
        let mut buffer = vec![0u8; validate_udp_datagram_limit(max_bytes)?];
        loop {
            let waiter = {
                let mut socket = lock_mutex(&self.inner.socket);
                let Some(socket) = socket.as_mut() else {
                    return Err(closed_resource_error());
                };
                match socket.recv_from(&mut buffer) {
                    Ok((bytes, address)) => {
                        buffer.truncate(bytes);
                        return Ok(Some(UdpDatagramValue {
                            address: address.to_string(),
                            data: buffer,
                        }));
                    }
                    Err(error) if is_retryable_network_error(&error) => socket.wait_handle()?,
                    Err(error) => return Err(error),
                }
            };
            match wait_for_fd_event(waiter.as_raw_fd(), host_io::POLLIN, deadline, cancellation) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::TimedOut => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }

    pub fn local_addr(&self) -> io::Result<String> {
        let socket = lock_mutex(&self.inner.socket);
        let Some(socket) = socket.as_ref() else {
            return Err(closed_resource_error());
        };
        Ok(socket.local_addr()?.to_string())
    }

    pub fn peer_addr(&self) -> io::Result<String> {
        let socket = lock_mutex(&self.inner.socket);
        let Some(socket) = socket.as_ref() else {
            return Err(closed_resource_error());
        };
        Ok(socket.peer_addr()?.to_string())
    }

    pub fn close(&self) {
        let mut socket = lock_mutex(&self.inner.socket);
        *socket = None;
    }
}

impl UnixListenerValue {
    fn from_std(listener: StdUnixListener) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(UnixListenerState {
                listener: Mutex::new(Some(listener)),
            }),
        })
    }

    pub fn bind(path: &str) -> io::Result<Self> {
        let path = path.to_string();
        let listener = run_blocking_io_with_deadline(
            move || {
                match std::fs::symlink_metadata(&path) {
                    Ok(_) => {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            "unix listener path already exists",
                        ));
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
                StdUnixListener::bind(path)
            },
            None,
            current_lightweight_task_cancellation().as_ref(),
        )?;
        Self::from_std(listener)
    }

    pub fn accept(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<UnixStreamValue> {
        let deadline = deadline_from_timeout(timeout)?;
        loop {
            // The lock is not held across the wait (see `WaitHandle`).
            let waiter = {
                let mut listener = lock_mutex(&self.inner.listener);
                let Some(listener) = listener.as_mut() else {
                    return Err(closed_resource_error());
                };
                match listener.accept() {
                    Ok((stream, _)) => return UnixStreamValue::from_std(stream),
                    Err(error) if is_would_block_or_timed_out(&error) => listener.try_clone()?,
                    Err(error) if is_transient_accept_error(&error) => continue,
                    Err(error) => return Err(error),
                }
            };
            wait_for_fd_event(waiter.as_raw_fd(), host_io::POLLIN, deadline, cancellation)?;
        }
    }

    pub fn close(&self) {
        let mut listener = lock_mutex(&self.inner.listener);
        *listener = None;
    }
}

impl UnixStreamValue {
    fn from_std(stream: StdUnixStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(UnixStreamState {
                stream: Mutex::new(Some(stream)),
                read_ahead: Mutex::new(ReadAheadBuffer::default()),
            }),
        })
    }

    pub fn connect(
        path: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Self> {
        Self::connect_with_deadline_and_operation(
            path,
            deadline_from_timeout(timeout)?,
            cancellation,
            StdUnixStream::connect,
        )
    }

    // Used by tests that need Unix.
    #[cfg_attr(not(unix), allow(dead_code))]
    #[cfg(test)]
    fn connect_with_operation<C>(
        path: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
        connect: C,
    ) -> io::Result<Self>
    where
        C: FnOnce(String) -> io::Result<StdUnixStream> + Send + 'static,
    {
        Self::connect_with_deadline_and_operation(
            path,
            deadline_from_timeout(timeout)?,
            cancellation,
            connect,
        )
    }

    fn connect_with_deadline_and_operation<C>(
        path: &str,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
        connect: C,
    ) -> io::Result<Self>
    where
        C: FnOnce(String) -> io::Result<StdUnixStream> + Send + 'static,
    {
        let path = path.to_string();
        let stream = run_blocking_io_with_deadline(move || connect(path), deadline, cancellation)?;
        Self::from_std(stream)
    }

    pub fn read_line(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<String>> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        let mut pending = lock_mutex(&self.inner.read_ahead);
        read_line_with_read_ahead(
            stream,
            &mut pending,
            deadline_from_timeout(timeout)?,
            cancellation,
        )
    }

    pub fn read_exact(
        &self,
        count: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Vec<u8>> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        let mut pending = lock_mutex(&self.inner.read_ahead);
        read_exact_with_deadline(
            &mut ReadAhead {
                stream,
                pending: &mut pending.bytes,
            },
            count,
            deadline_from_timeout(timeout)?,
            cancellation,
        )
    }

    pub fn write_all(
        &self,
        text: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        let mut stream = lock_mutex(&self.inner.stream);
        let Some(stream) = stream.as_mut() else {
            return Err(closed_resource_error());
        };
        write_all_with_deadline(
            stream,
            text.as_bytes(),
            deadline_from_timeout(timeout)?,
            cancellation,
        )
    }

    pub fn close(&self) {
        let mut stream = lock_mutex(&self.inner.stream);
        *stream = None;
        lock_mutex(&self.inner.read_ahead).bytes.clear();
    }
}

impl TlsListenerValue {
    pub fn bind(address: &str, cert_pem_path: &str, key_pem_path: &str) -> io::Result<Self> {
        let address = address.to_string();
        let cert_pem_path = cert_pem_path.to_string();
        let key_pem_path = key_pem_path.to_string();
        let cancellation = current_lightweight_task_cancellation();
        let (listener, cert_pem, key_pem) = run_blocking_io_with_deadline(
            move || {
                Ok((
                    StdTcpListener::bind(address)?,
                    read_tls_config_file(&cert_pem_path, "TLS certificate PEM")?,
                    read_tls_config_file(&key_pem_path, "TLS private key PEM")?,
                ))
            },
            None,
            cancellation.as_ref(),
        )?;
        let config = run_protocol_step_before(
            move || build_tls_server_config(cert_pem, key_pem),
            None,
            cancellation.as_ref(),
        )?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(TlsListenerState {
                listener: Mutex::new(Some(listener)),
                config,
            }),
        })
    }

    pub fn accept(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<TlsStreamValue> {
        let deadline = deadline_from_timeout(timeout)?;
        let mut pending = VecDeque::new();
        loop {
            // The wait below polls a duplicate, so a `close` from another
            // task cannot close the descriptor under it.
            let (waiter, accepted) = {
                let mut listener = lock_mutex(&self.inner.listener);
                let Some(listener) = listener.as_mut() else {
                    return Err(closed_resource_error());
                };
                let mut accepted = Vec::new();
                loop {
                    match listener.accept() {
                        Ok((stream, _)) => accepted.push(stream),
                        Err(error) if is_would_block_or_timed_out(&error) => break,
                        Err(error) if is_transient_accept_error(&error) => {}
                        Err(error) => return Err(error),
                    }
                }
                (listener.wait_handle()?, accepted)
            };
            for stream in accepted {
                let config = self.inner.config.clone();
                let handshake_deadline = tls_handshake_deadline(deadline)?;
                pending.push_back(run_protocol_step_before(
                    move || {
                        stream.set_nonblocking(true)?;
                        let connection = ServerConnection::new(config).map_err(io::Error::other)?;
                        Ok(PendingTlsServerHandshake {
                            stream: rustls::StreamOwned::new(connection, stream),
                            deadline: handshake_deadline,
                        })
                    },
                    deadline,
                    cancellation,
                )?);
            }

            let pending_count = pending.len();
            for _ in 0..pending_count {
                let Some(mut handshake) = pending.pop_front() else {
                    break;
                };
                match advance_tls_server_handshake(
                    handshake.stream,
                    handshake.deadline,
                    cancellation,
                ) {
                    Ok((mut stream, true)) => {
                        finalize_tls_server_stream_for_runtime(&mut stream)?;
                        return Ok(TlsStreamValue {
                            inner: Arc::new(TlsStreamState {
                                stream: Mutex::new(Some(TlsStreamKind::Server(stream))),
                                busy: AtomicBool::new(false),
                                closed: AtomicBool::new(false),
                            }),
                        });
                    }
                    Ok((stream, false)) => {
                        handshake.stream = stream;
                        pending.push_back(handshake);
                    }
                    Err(error) => {
                        if cancellation.is_some_and(CancellationContext::is_cancelled) {
                            return Err(error);
                        }
                    }
                }
            }

            wait_for_tls_listener_progress(
                waiter.as_raw_fd(),
                pending.is_empty(),
                deadline,
                cancellation,
            )?;
        }
    }

    pub fn local_addr(&self) -> io::Result<String> {
        let listener = lock_mutex(&self.inner.listener);
        let Some(listener) = listener.as_ref() else {
            return Err(closed_resource_error());
        };
        Ok(listener.local_addr()?.to_string())
    }

    pub fn close(&self) {
        let mut listener = lock_mutex(&self.inner.listener);
        *listener = None;
    }
}

fn complete_tls_client_handshake(
    mut stream: rustls::StreamOwned<ClientConnection, StdTcpStream>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<rustls::StreamOwned<ClientConnection, StdTcpStream>> {
    while stream.conn.is_handshaking() {
        check_deadline_and_cancellation(deadline, cancellation)?;
        let (returned, result) = run_protocol_state_step(
            stream,
            |stream| stream.conn.complete_io(&mut stream.sock),
            deadline,
            cancellation,
        )?;
        stream = returned;
        let result = match result {
            Ok(result) => result,
            Err(error) => Err(error),
        };
        check_deadline_and_cancellation(deadline, cancellation)?;
        match result {
            Ok(_) => {}
            Err(error) if is_retryable_network_error(&error) => {
                wait_for_fd_event(
                    stream.sock.as_raw_fd(),
                    host_io::POLLIN | host_io::POLLOUT,
                    deadline,
                    cancellation,
                )?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(stream)
}

fn advance_tls_server_handshake(
    mut stream: rustls::StreamOwned<ServerConnection, StdTcpStream>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<(rustls::StreamOwned<ServerConnection, StdTcpStream>, bool)> {
    while stream.conn.is_handshaking() {
        check_deadline_and_cancellation(deadline, cancellation)?;
        let (returned, result) = run_protocol_state_step(
            stream,
            |stream| stream.conn.complete_io(&mut stream.sock),
            deadline,
            cancellation,
        )?;
        stream = returned;
        let result = match result {
            Ok(result) => result,
            Err(error) => Err(error),
        };
        check_deadline_and_cancellation(deadline, cancellation)?;
        match result {
            Ok(_) => {}
            Err(error) if is_retryable_network_error(&error) => return Ok((stream, false)),
            Err(error) => return Err(error),
        }
    }
    Ok((stream, true))
}

fn finalize_tls_server_stream_for_runtime(
    _stream: &mut rustls::StreamOwned<ServerConnection, StdTcpStream>,
) -> io::Result<()> {
    Ok(())
}

fn tls_stream_raw_fd(stream: &TlsStreamKind) -> RawIo {
    match stream {
        TlsStreamKind::Client(stream) => stream.sock.as_raw_fd(),
        TlsStreamKind::Server(stream) => stream.sock.as_raw_fd(),
    }
}

const MAX_TLS_READ_STEP_BYTES: usize = 64 * 1024;

fn tls_read_step(
    stream: TlsStreamKind,
    max_bytes: usize,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<(TlsStreamKind, io::Result<Vec<u8>>)> {
    let step_bytes = max_bytes.min(MAX_TLS_READ_STEP_BYTES);
    let (stream, result) = run_protocol_state_step(
        stream,
        move |stream| {
            let mut bytes = vec![0u8; step_bytes];
            let count = match stream {
                TlsStreamKind::Client(stream) => stream.read(&mut bytes),
                TlsStreamKind::Server(stream) => stream.read(&mut bytes),
            }?;
            bytes.truncate(count);
            Ok(bytes)
        },
        deadline,
        cancellation,
    )?;
    Ok((
        stream,
        match result {
            Ok(result) => result,
            Err(error) => Err(error),
        },
    ))
}

fn tls_write_step(
    stream: TlsStreamKind,
    bytes: Vec<u8>,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<(TlsStreamKind, io::Result<usize>)> {
    let (stream, result) = run_protocol_state_step(
        stream,
        move |stream| match stream {
            TlsStreamKind::Client(stream) => stream.write(&bytes),
            TlsStreamKind::Server(stream) => stream.write(&bytes),
        },
        deadline,
        cancellation,
    )?;
    Ok((
        stream,
        match result {
            Ok(result) => result,
            Err(error) => Err(error),
        },
    ))
}

fn tls_client_read_some_owned(
    mut stream: TlsClientStream,
    max_bytes: usize,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<(TlsClientStream, Option<Vec<u8>>)> {
    loop {
        check_deadline_and_cancellation(deadline, cancellation)?;
        let (returned, result) = tls_read_step(
            TlsStreamKind::Client(stream),
            max_bytes,
            deadline,
            cancellation,
        )?;
        let TlsStreamKind::Client(returned) = returned else {
            unreachable!("TLS client read step returned a server stream")
        };
        stream = returned;
        check_deadline_and_cancellation(deadline, cancellation)?;
        match result {
            Ok(bytes) if bytes.is_empty() => return Ok((stream, None)),
            Ok(bytes) => return Ok((stream, Some(bytes))),
            Err(error) if is_retryable_network_error(&error) => wait_for_fd_event(
                stream.sock.as_raw_fd(),
                host_io::POLLIN | host_io::POLLOUT,
                deadline,
                cancellation,
            )?,
            Err(error) => return Err(error),
        }
    }
}

fn write_all_tls_client_owned(
    mut stream: rustls::StreamOwned<ClientConnection, StdTcpStream>,
    bytes: &[u8],
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<rustls::StreamOwned<ClientConnection, StdTcpStream>> {
    let mut written = 0usize;
    while written < bytes.len() {
        check_deadline_and_cancellation(deadline, cancellation)?;
        let pending = bytes[written..].to_vec();
        let (returned, result) = tls_write_step(
            TlsStreamKind::Client(stream),
            pending,
            deadline,
            cancellation,
        )?;
        let TlsStreamKind::Client(returned) = returned else {
            unreachable!("TLS client write step returned a server stream")
        };
        stream = returned;
        check_deadline_and_cancellation(deadline, cancellation)?;
        match result {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "stream ended before enough bytes were written",
                ));
            }
            Ok(count) => written += count,
            Err(error) if is_retryable_network_error(&error) => wait_for_fd_event(
                stream.sock.as_raw_fd(),
                host_io::POLLIN | host_io::POLLOUT,
                deadline,
                cancellation,
            )?,
            Err(error) => return Err(error),
        }
    }
    Ok(stream)
}

impl TlsStreamValue {
    fn take_stream_for_step(&self) -> io::Result<TlsStreamKind> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(closed_resource_error());
        }
        lock_mutex(&self.inner.stream)
            .take()
            .ok_or_else(|| io::Error::other("TLS stream state is temporarily unavailable"))
    }

    fn restore_stream_after_step(&self, stream: TlsStreamKind) {
        *lock_mutex(&self.inner.stream) = Some(stream);
    }

    pub fn connect(
        address: &str,
        server_name: &str,
        ca_pem_path: Option<&str>,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Self> {
        Self::connect_before(
            address,
            server_name,
            ca_pem_path,
            deadline_from_timeout(timeout)?,
            cancellation,
        )
    }

    fn connect_before(
        address: &str,
        server_name: &str,
        ca_pem_path: Option<&str>,
        deadline: Option<Instant>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Self> {
        let ca_pem = ca_pem_path
            .filter(|path| !path.is_empty())
            .map(|path| {
                let path = path.to_string();
                run_blocking_io_with_deadline(
                    move || read_tls_config_file(&path, "TLS CA PEM"),
                    deadline,
                    cancellation,
                )
            })
            .transpose()?;
        let tcp = TcpStreamValue::connect_before(address, deadline, cancellation)?;
        let mut guard = lock_mutex(&tcp.inner.stream);
        let Some(stream) = guard.take() else {
            return Err(closed_resource_error());
        };
        drop(guard);
        let server_name = server_name.to_string();
        let stream = run_protocol_step_before(
            move || {
                ensure_rustls_crypto_provider();
                let config = ClientConfig::builder()
                    .with_root_certificates(build_tls_root_store(ca_pem)?)
                    .with_no_client_auth();
                let server_name = ServerName::try_from(server_name).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid TLS server name")
                })?;
                let connection = ClientConnection::new(Arc::new(config), server_name)
                    .map_err(io::Error::other)?;
                Ok(rustls::StreamOwned::new(connection, stream))
            },
            deadline,
            cancellation,
        )?;
        let stream =
            complete_tls_client_handshake(stream, tls_handshake_deadline(deadline)?, cancellation)?;
        Ok(Self {
            inner: Arc::new(TlsStreamState {
                stream: Mutex::new(Some(TlsStreamKind::Client(stream))),
                busy: AtomicBool::new(false),
                closed: AtomicBool::new(false),
            }),
        })
    }

    pub fn read_line(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<String>> {
        self.read_line_with_limit(MAX_STREAM_READ_BYTES, timeout, cancellation)
    }

    fn read_line_with_limit(
        &self,
        limit: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Option<String>> {
        let deadline = deadline_from_timeout(timeout)?;
        let _operation = acquire_protocol_operation(&self.inner.busy, deadline, cancellation)?;
        let mut buffer = Vec::new();
        loop {
            check_deadline_and_cancellation(deadline, cancellation)?;
            validate_read_line_capacity_with_limit(buffer.len(), limit)?;
            let stream = self.take_stream_for_step()?;
            let (stream, result) = tls_read_step(stream, 1, deadline, cancellation)?;
            let fd = tls_stream_raw_fd(&stream);
            self.restore_stream_after_step(stream);
            check_deadline_and_cancellation(deadline, cancellation)?;
            match result {
                Ok(bytes) if bytes.is_empty() && buffer.is_empty() => return Ok(None),
                Ok(bytes) if bytes.is_empty() => {
                    return String::from_utf8(buffer)
                        .map(trim_line_endings)
                        .map(Some)
                        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
                }
                Ok(bytes) => {
                    buffer.extend_from_slice(&bytes);
                    if buffer.last() == Some(&b'\n') {
                        return String::from_utf8(buffer)
                            .map(trim_line_endings)
                            .map(Some)
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
                    }
                }
                Err(error) if is_retryable_network_error(&error) => wait_for_fd_event(
                    fd,
                    host_io::POLLIN | host_io::POLLOUT,
                    deadline,
                    cancellation,
                )?,
                Err(error) => return Err(error),
            }
        }
    }

    pub fn read_exact(
        &self,
        count: usize,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<Vec<u8>> {
        validate_requested_read_size("read_exact(...)", count)?;
        let deadline = deadline_from_timeout(timeout)?;
        let _operation = acquire_protocol_operation(&self.inner.busy, deadline, cancellation)?;
        let mut output = Vec::with_capacity(count.min(MAX_TLS_READ_STEP_BYTES));
        while output.len() < count {
            check_deadline_and_cancellation(deadline, cancellation)?;
            let stream = self.take_stream_for_step()?;
            let (stream, result) =
                tls_read_step(stream, count - output.len(), deadline, cancellation)?;
            let fd = tls_stream_raw_fd(&stream);
            self.restore_stream_after_step(stream);
            check_deadline_and_cancellation(deadline, cancellation)?;
            match result {
                Ok(bytes) if bytes.is_empty() => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "stream ended before enough bytes were read",
                    ));
                }
                Ok(bytes) => output.extend_from_slice(&bytes),
                Err(error) if is_retryable_network_error(&error) => wait_for_fd_event(
                    fd,
                    host_io::POLLIN | host_io::POLLOUT,
                    deadline,
                    cancellation,
                )?,
                Err(error) => return Err(error),
            }
        }
        Ok(output)
    }

    pub fn write_all(
        &self,
        text: &str,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<()> {
        let deadline = deadline_from_timeout(timeout)?;
        let _operation = acquire_protocol_operation(&self.inner.busy, deadline, cancellation)?;
        let bytes = text.as_bytes();
        let mut written = 0usize;
        while written < bytes.len() {
            check_deadline_and_cancellation(deadline, cancellation)?;
            let stream = self.take_stream_for_step()?;
            let pending = bytes[written..].to_vec();
            let (stream, result) = tls_write_step(stream, pending, deadline, cancellation)?;
            let fd = tls_stream_raw_fd(&stream);
            self.restore_stream_after_step(stream);
            check_deadline_and_cancellation(deadline, cancellation)?;
            match result {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "stream ended before enough bytes were written",
                    ));
                }
                Ok(count) => written += count,
                Err(error) if is_retryable_network_error(&error) => wait_for_fd_event(
                    fd,
                    host_io::POLLIN | host_io::POLLOUT,
                    deadline,
                    cancellation,
                )?,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    pub fn close(&self) {
        if self.inner.closed.load(Ordering::Acquire) {
            return;
        }
        let Some((_operation, stream)) = take_protocol_stream_for_close(
            &self.inner.busy,
            &self.inner.closed,
            &self.inner.stream,
            shutdown_tls_stream,
        ) else {
            return;
        };
        let _ = run_protocol_step(move || {
            match stream {
                TlsStreamKind::Client(mut stream) => {
                    stream.conn.send_close_notify();
                    let _ = stream.conn.complete_io(&mut stream.sock);
                    let _ = stream.sock.shutdown(Shutdown::Both);
                }
                TlsStreamKind::Server(mut stream) => {
                    stream.conn.send_close_notify();
                    let _ = stream.conn.complete_io(&mut stream.sock);
                    let _ = stream.sock.shutdown(Shutdown::Both);
                }
            }
            Ok(())
        });
    }
}

impl HttpListenerValue {
    pub fn bind(address: &str) -> io::Result<Self> {
        let address = address.to_string();
        let listener = run_blocking_io_with_deadline(
            move || StdTcpListener::bind(address),
            None,
            current_lightweight_task_cancellation().as_ref(),
        )?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(HttpListenerState {
                http2: http_listener::incoming(),
                listener: Mutex::new(Some(listener)),
            }),
        })
    }

    pub fn accept(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<HttpExchangeValue> {
        let deadline = deadline_from_timeout(timeout)?;
        loop {
            let stream = loop {
                // The lock is not held across the wait (see `WaitHandle`).
                let waiter = {
                    let mut listener = lock_mutex(&self.inner.listener);
                    let Some(listener) = listener.as_mut() else {
                        return Err(closed_resource_error());
                    };
                    if let Some(request) = self.inner.http2.next() {
                        return Ok(request);
                    }
                    match listener.accept() {
                        Ok((stream, _)) => break TcpStreamValue::from_std(stream)?,
                        Err(error) if is_would_block_or_timed_out(&error) => {
                            listener.wait_handle()?
                        }
                        Err(error) if is_transient_accept_error(&error) => continue,
                        Err(error) => return Err(error),
                    }
                };
                self.inner
                    .http2
                    .wait(waiter.as_raw_fd(), deadline, cancellation)?;
            };
            // One client has a bounded time to send its request, so a slow
            // client delays the next one by at most that long. What goes
            // wrong with one client closes that client only: the accept
            // fails for its own timeout or cancellation alone.
            let client_deadline = deadline_capped(deadline, HTTP_SERVER_CLIENT_TIMEOUT);
            let mut raw_stream_guard = lock_mutex(&stream.inner.stream);
            let Some(mut raw_stream) = raw_stream_guard.take() else {
                return Err(closed_resource_error());
            };
            drop(raw_stream_guard);
            // A streamed response is many small writes. Nagle's algorithm
            // would hold each until the client acknowledged the one before.
            let _ = raw_stream.set_nodelay(true);
            let request =
                match http_listener::prior_knowledge(&raw_stream, client_deadline, cancellation) {
                    Ok(true) => {
                        self.inner.http2.start(raw_stream);
                        check_deadline_and_cancellation(deadline, cancellation)?;
                        continue;
                    }
                    Ok(false) => read_http_request_from_stream(
                        &mut raw_stream,
                        client_deadline,
                        cancellation,
                    ),
                    Err(error) => Err(error),
                };
            *lock_mutex(&stream.inner.stream) = Some(raw_stream);
            let (method, path, headers, body) = match request {
                Ok(request) => request,
                Err(error) => {
                    let status = if is_http_message_too_large_error(&error) {
                        Some(413)
                    } else if is_http_headers_too_large_error(&error) {
                        Some(431)
                    } else if is_http_bad_request_error(&error) {
                        Some(400)
                    } else if error.kind() == io::ErrorKind::InvalidInput {
                        // A framing this server does not read, such as a
                        // transfer coding other than chunked.
                        Some(501)
                    } else {
                        None
                    };
                    let raw_stream = lock_mutex(&stream.inner.stream).take();
                    if let (Some(status), Some(mut raw_stream)) = (status, raw_stream) {
                        let _ = write_http_response_to_stream(
                            &mut raw_stream,
                            status,
                            Vec::new(),
                            b"",
                            client_deadline,
                            cancellation,
                        );
                    }
                    stream.close();
                    check_deadline_and_cancellation(deadline, cancellation)?;
                    continue;
                }
            };
            return Ok(HttpExchangeValue {
                inner: Arc::new(HttpExchangeState {
                    response: Mutex::new(Some(http_listener::Response::Ready(stream))),
                    _budget: None,
                    method,
                    path,
                    headers,
                    body,
                }),
            });
        }
    }

    pub fn local_addr(&self) -> io::Result<String> {
        let listener = lock_mutex(&self.inner.listener);
        let Some(listener) = listener.as_ref() else {
            return Err(closed_resource_error());
        };
        Ok(listener.local_addr()?.to_string())
    }

    pub fn close(&self) {
        let mut listener = lock_mutex(&self.inner.listener);
        *listener = None;
        self.inner.http2.close();
    }
}

impl HttpExchangeValue {
    pub fn method(&self) -> String {
        self.inner.method.clone()
    }

    pub fn path(&self) -> String {
        self.inner.path.clone()
    }

    pub fn headers(&self) -> Vec<(String, String)> {
        self.inner.headers.clone()
    }

    pub fn body_text(&self) -> io::Result<String> {
        io_decode_utf8(&self.inner.body)
    }

    pub fn body_bytes(&self) -> Vec<u8> {
        self.inner.body.clone()
    }

    pub fn respond_text(
        &self,
        status: i32,
        body: &str,
        headers: Vec<(String, String)>,
    ) -> io::Result<()> {
        self.respond_bytes(status, body.as_bytes(), headers)
    }

    pub fn respond_bytes(
        &self,
        status: i32,
        body: &[u8],
        headers: Vec<(String, String)>,
    ) -> io::Result<()> {
        self.begin_response(status, headers, Some(body))
    }
}

impl WebSocketListenerValue {
    pub fn bind(address: &str) -> io::Result<Self> {
        let address = address.to_string();
        let listener = run_blocking_io_with_deadline(
            move || StdTcpListener::bind(address),
            None,
            current_lightweight_task_cancellation().as_ref(),
        )?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            inner: Arc::new(WebSocketListenerState {
                listener: Mutex::new(Some(listener)),
            }),
        })
    }

    pub fn accept(&self, timeout: Option<StdDuration>) -> io::Result<WebSocketValue> {
        let listener = {
            let listener = lock_mutex(&self.inner.listener);
            let Some(listener) = listener.as_ref() else {
                return Err(closed_resource_error());
            };
            listener.try_clone()?
        };
        // A duplicate of a Windows socket starts in blocking mode.
        listener.set_nonblocking(true)?;
        let deadline = deadline_from_timeout(timeout)?;
        let cancellation = current_lightweight_task_cancellation();
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    // A client whose handshake fails or stalls is dropped,
                    // and the listener goes on to the next one.
                    let handshake_deadline = deadline_capped(deadline, WEBSOCKET_HANDSHAKE_TIMEOUT);
                    let mut state = match accept_websocket_stream(
                        stream,
                        handshake_deadline,
                        cancellation.as_ref(),
                    ) {
                        Ok(state) => state,
                        Err(_) => {
                            check_deadline_and_cancellation(deadline, cancellation.as_ref())?;
                            continue;
                        }
                    };
                    websocket_set_nonblocking(&mut state, true)?;
                    return Ok(WebSocketValue {
                        inner: Arc::new(WebSocketState {
                            socket: Mutex::new(Some(state)),
                            busy: AtomicBool::new(false),
                            closed: AtomicBool::new(false),
                        }),
                    });
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    wait_for_fd_event(
                        listener.as_raw_fd(),
                        host_io::POLLIN,
                        deadline,
                        cancellation.as_ref(),
                    )?;
                }
                Err(error) if is_transient_accept_error(&error) => {}
                Err(error) => return Err(error),
            }
        }
    }

    pub fn local_addr(&self) -> io::Result<String> {
        let listener = lock_mutex(&self.inner.listener);
        let Some(listener) = listener.as_ref() else {
            return Err(closed_resource_error());
        };
        Ok(listener.local_addr()?.to_string())
    }
}

impl WebSocketValue {
    fn take_socket_for_step(&self) -> io::Result<WebSocketStateKind> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(closed_resource_error());
        }
        lock_mutex(&self.inner.socket)
            .take()
            .ok_or_else(|| io::Error::other("websocket state is temporarily unavailable"))
    }

    fn restore_socket_after_step(&self, socket: WebSocketStateKind) {
        *lock_mutex(&self.inner.socket) = Some(socket);
    }

    pub fn connect(url: &str, timeout: Option<StdDuration>) -> io::Result<Self> {
        {
            let deadline = deadline_from_timeout(timeout)?;
            let cancellation = current_lightweight_task_cancellation();
            let url = url.to_string();
            let (request, address) = run_protocol_step_before(
                move || {
                    let parsed = url::Url::parse(&url).map_err(io::Error::other)?;
                    // Checked before dialing, so no other scheme opens a
                    // connection.
                    if !matches!(parsed.scheme(), "ws" | "wss") {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!(
                                "websocket URL scheme must be `ws` or `wss`, not `{}`",
                                parsed.scheme()
                            ),
                        ));
                    }
                    let request = websocket_client_request(&parsed)?;
                    let host = parsed.host_str().ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "websocket URL is missing a host",
                        )
                    })?;
                    let port = parsed.port_or_known_default().ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "websocket URL is missing a known port",
                        )
                    })?;
                    let address = if host.contains(':') && !host.starts_with('[') {
                        format!("[{host}]:{port}")
                    } else {
                        format!("{host}:{port}")
                    };
                    Ok((request, address))
                },
                deadline,
                cancellation.as_ref(),
            )?;
            let tcp = TcpStreamValue::connect_before(&address, deadline, cancellation.as_ref())?;
            let mut guard = lock_mutex(&tcp.inner.stream);
            let Some(stream) = guard.take() else {
                return Err(closed_resource_error());
            };
            drop(guard);
            let mut state =
                connect_websocket_stream(stream, request, deadline, cancellation.as_ref())?;
            websocket_set_nonblocking(&mut state, true)?;
            Ok(Self {
                inner: Arc::new(WebSocketState {
                    socket: Mutex::new(Some(state)),
                    busy: AtomicBool::new(false),
                    closed: AtomicBool::new(false),
                }),
            })
        }
    }

    pub fn send_text(&self, text: &str, timeout: Option<StdDuration>) -> io::Result<()> {
        self.send_message(Message::Text(text.into()), timeout)
    }

    pub fn send_bytes(&self, bytes: &[u8], timeout: Option<StdDuration>) -> io::Result<()> {
        self.send_message(Message::Binary(bytes.into()), timeout)
    }

    #[allow(clippy::result_large_err)]
    fn send_message(&self, message: Message, timeout: Option<StdDuration>) -> io::Result<()> {
        let deadline = deadline_from_timeout(timeout)?;
        let cancellation = current_lightweight_task_cancellation();
        let _operation =
            acquire_protocol_operation(&self.inner.busy, deadline, cancellation.as_ref())?;
        // The message until it is queued in the socket's write buffer. A
        // write that would block has queued it already, so the next step
        // only flushes; sending it again would send it twice.
        let mut message = Some(message);
        loop {
            check_deadline_and_cancellation(deadline, cancellation.as_ref())?;
            let socket = self.take_socket_for_step()?;
            let ((returned_socket, returned_message), result) = run_protocol_state_step(
                (socket, message),
                |(socket, message)| match (socket, message.take()) {
                    (WebSocketStateKind::Plain(socket), Some(message)) => socket.send(message),
                    (WebSocketStateKind::Plain(socket), None) => socket.flush(),
                    (WebSocketStateKind::MaybeTls(socket), Some(message)) => socket.send(message),
                    (WebSocketStateKind::MaybeTls(socket), None) => socket.flush(),
                },
                deadline,
                cancellation.as_ref(),
            )?;
            message = returned_message;
            let fd = websocket_raw_fd(&returned_socket);
            self.restore_socket_after_step(returned_socket);
            check_deadline_and_cancellation(deadline, cancellation.as_ref())?;
            let fd = fd?;
            let result = result?;
            match result {
                Ok(()) => return Ok(()),
                Err(tungstenite::Error::WriteBufferFull(returned)) => {
                    message = Some(returned);
                    wait_for_fd_event(fd, host_io::POLLOUT, deadline, cancellation.as_ref())?;
                }
                Err(tungstenite::Error::Io(error)) if is_retryable_network_error(&error) => {
                    wait_for_fd_event(fd, host_io::POLLOUT, deadline, cancellation.as_ref())?;
                }
                Err(error) => return Err(websocket_error_to_io(error)),
            }
        }
    }

    pub fn recv_text(&self, timeout: Option<StdDuration>) -> io::Result<Option<String>> {
        let message = match self.recv_message(timeout)? {
            Some(message) => message,
            None => return Ok(None),
        };
        match message {
            Message::Text(text) => Ok(Some(text.to_string())),
            Message::Binary(bytes) => Ok(Some(io_decode_utf8(bytes.as_slice())?)),
            Message::Close(_) => Ok(None),
            _ => Ok(None),
        }
    }

    pub fn recv_bytes(&self, timeout: Option<StdDuration>) -> io::Result<Option<Vec<u8>>> {
        let message = match self.recv_message(timeout)? {
            Some(message) => message,
            None => return Ok(None),
        };
        match message {
            Message::Text(text) => Ok(Some(text.as_str().as_bytes().to_vec())),
            Message::Binary(bytes) => Ok(Some(bytes.as_slice().to_vec())),
            Message::Close(_) => Ok(None),
            _ => Ok(None),
        }
    }

    #[allow(clippy::result_large_err)]
    fn recv_message(&self, timeout: Option<StdDuration>) -> io::Result<Option<Message>> {
        let deadline = deadline_from_timeout(timeout)?;
        let cancellation = current_lightweight_task_cancellation();
        let _operation =
            acquire_protocol_operation(&self.inner.busy, deadline, cancellation.as_ref())?;
        loop {
            check_deadline_and_cancellation(deadline, cancellation.as_ref())?;
            let socket = self.take_socket_for_step()?;
            let (socket, result) = run_protocol_state_step(
                socket,
                |socket| match socket {
                    WebSocketStateKind::Plain(socket) => socket.read(),
                    WebSocketStateKind::MaybeTls(socket) => socket.read(),
                },
                deadline,
                cancellation.as_ref(),
            )?;
            let fd = websocket_raw_fd(&socket);
            self.restore_socket_after_step(socket);
            check_deadline_and_cancellation(deadline, cancellation.as_ref())?;
            let fd = fd?;
            let result = result?;
            match result {
                Ok(Message::Close(_)) => return Ok(None),
                // A control frame is not a message to hand out: the socket
                // answers a ping itself, and the read goes on.
                Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => {}
                Ok(message) => return Ok(Some(message)),
                Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                    return Ok(None);
                }
                Err(tungstenite::Error::Io(error)) if is_retryable_network_error(&error) => {
                    wait_for_fd_event(
                        fd,
                        host_io::POLLIN | host_io::POLLOUT,
                        deadline,
                        cancellation.as_ref(),
                    )?;
                }
                Err(error) => return Err(websocket_error_to_io(error)),
            }
        }
    }

    pub fn close(&self) -> io::Result<()> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(closed_resource_error());
        }
        let Some((_operation, socket)) = take_protocol_stream_for_close(
            &self.inner.busy,
            &self.inner.closed,
            &self.inner.socket,
            shutdown_websocket,
        ) else {
            return Ok(());
        };
        let (_socket, result) = run_protocol_state_step(
            socket,
            |socket| match socket {
                WebSocketStateKind::Plain(socket) => {
                    socket.close(None).map_err(websocket_error_to_io)
                }
                WebSocketStateKind::MaybeTls(socket) => {
                    socket.close(None).map_err(websocket_error_to_io)
                }
            },
            None,
            None,
        )?;
        match result {
            Ok(result) => result,
            Err(error) => Err(error),
        }
    }
}

pub fn io_read_line() -> io::Result<Option<String>> {
    let mut stdin = io::stdin().lock();
    let mut buffer = String::new();
    let bytes = stdin.read_line(&mut buffer)?;
    if bytes == 0 {
        return Ok(None);
    }
    Ok(Some(trim_line_endings(buffer)))
}

impl CancellationContext {
    pub fn merged(&self, other: &CancellationContext) -> CancellationContext {
        let flags = self
            .flags
            .iter()
            .chain(other.flags.iter())
            .cloned()
            .collect();
        CancellationContext { flags }
    }

    pub fn is_cancelled(&self) -> bool {
        self.flags.iter().any(|flag| flag.load(Ordering::SeqCst))
    }

    fn subscribe_reactor(&self, subscription: &ReactorSubscription) {
        for flag in self.flags.iter() {
            flag.subscribe(subscription);
        }
    }

    fn unsubscribe_reactor(&self, subscription: &ReactorSubscription) {
        for flag in self.flags.iter() {
            flag.unsubscribe(subscription);
        }
    }
}

pub fn poll_cancellation(cancellation: &CancellationContext) -> bool {
    if cancellation.is_cancelled() {
        return true;
    }
    let _ = yield_now_current_lightweight_task();
    cancellation.is_cancelled()
}

impl TaskGroupValue {
    pub fn new(parent: &CancellationContext) -> Self {
        Self {
            inner: Arc::new(TaskGroupState {
                tasks: Mutex::new(Vec::new()),
                cancel_flag: Arc::new(RuntimeWakeSignal::new(false)),
                failure_wake_flag: Arc::new(RuntimeWakeSignal::new(false)),
                completion_wake_flag: Arc::new(RuntimeWakeSignal::new(false)),
                parent_flags: parent.flags.clone(),
            }),
        }
    }

    pub fn child_cancellation(&self) -> CancellationContext {
        let flags = self
            .inner
            .parent_flags
            .iter()
            .chain([&self.inner.cancel_flag])
            .cloned()
            .collect();
        CancellationContext { flags }
    }

    pub fn queue_iteration_signal(&self) -> CancellationContext {
        CancellationContext {
            flags: Arc::new([
                self.inner.cancel_flag.clone(),
                self.inner.failure_wake_flag.clone(),
                self.inner.completion_wake_flag.clone(),
            ]),
        }
    }

    // Task-start adapters invoke this during prepared-task publication, before
    // the prepared task enters any worker inbox. A later drain therefore sees
    // the complete task set even when the selected worker is already idle.
    pub fn register_task(&self, task: TaskValue) {
        task.register_group_failure_wake_flag(self.inner.failure_wake_flag.clone());
        // The first child failure cancels the group, so its siblings stop
        // instead of running on for a scope that is going to fail anyway.
        task.register_group_failure_wake_flag(self.inner.cancel_flag.clone());
        task.register_group_completion_wake_flag(self.inner.completion_wake_flag.clone());
        lock_mutex(&self.inner.tasks).push(task);
    }

    pub fn cancel(&self) {
        self.inner.cancel_flag.store(true, Ordering::SeqCst);
        notify_runtime_scheduler_if_started();
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancel_flag.load(Ordering::SeqCst)
    }

    pub fn has_unobserved_error(&self) -> bool {
        lock_mutex(&self.inner.tasks)
            .iter()
            .any(|task| task.unobserved_error().is_some())
    }

    pub fn clear_failure_wake_if_no_unobserved_error(&self) {
        if !self.has_unobserved_error() {
            self.inner.failure_wake_flag.store(false, Ordering::SeqCst);
        }
    }

    pub fn all_registered_tasks_completed(&self) -> bool {
        let tasks = lock_mutex(&self.inner.tasks);
        tasks.iter().all(TaskValue::is_completed)
    }

    pub fn clear_completion_wake_if_tasks_still_running(&self) {
        if !self.all_registered_tasks_completed() {
            self.inner
                .completion_wake_flag
                .store(false, Ordering::SeqCst);
        }
    }

    // Invariant: callers drain only after they have finished registering tasks for the group.
    pub fn drain_tasks(&self) -> Vec<TaskValue> {
        let mut tasks = lock_mutex(&self.inner.tasks);
        std::mem::take(&mut *tasks)
    }
}

#[derive(Default)]
struct TaskReachabilitySearch {
    task_visiting: HashSet<usize>,
    task_memo: HashMap<usize, bool>,
    recv_channel_visiting: HashSet<(usize, bool)>,
    recv_channel_memo: HashMap<(usize, bool), bool>,
    send_channel_visiting: HashSet<usize>,
    send_channel_memo: HashMap<usize, bool>,
    channel_expansions: usize,
}

fn reachable_channel_candidate(
    tasks: impl IntoIterator<Item = TaskValue>,
    search: &mut TaskReachabilitySearch,
    seen: &mut HashSet<usize>,
) -> bool {
    tasks.into_iter().any(|task| {
        let identity = Arc::as_ptr(&task.inner) as usize;
        seen.insert(identity) && !task.is_completed() && task.can_make_reachable_progress(search)
    })
}

fn recv_channel_has_reachable_waker(
    channel: &ChannelValue,
    ignore_closed: bool,
    search: &mut TaskReachabilitySearch,
) -> bool {
    let identity = Arc::as_ptr(&channel.inner) as usize;
    let key = (identity, ignore_closed);
    if let Some(reachable) = search.recv_channel_memo.get(&key) {
        return *reachable;
    }
    if !search.recv_channel_visiting.insert(key) {
        return false;
    }
    search.channel_expansions += 1;

    let mut reachable = channel.is_ready_for_scheduler_recv(ignore_closed)
        || (channel.inner.host_completion && channel.is_open());
    if !reachable {
        let mut seen = HashSet::new();
        reachable =
            reachable_channel_candidate(channel.registered_sender_tasks(), search, &mut seen);
        if !reachable && channel.is_open() {
            reachable =
                reachable_channel_candidate(channel.registered_task_handles(), search, &mut seen);
        }
        if !reachable {
            // A completing sender may have made the queue ready between the
            // initial state read and the weak-owner traversal.
            reachable = channel.is_ready_for_scheduler_recv(ignore_closed);
        }
    }

    search.recv_channel_visiting.remove(&key);
    search.recv_channel_memo.insert(key, reachable);
    reachable
}

fn send_channel_has_reachable_waker(
    channel: &ChannelValue,
    search: &mut TaskReachabilitySearch,
) -> bool {
    let identity = Arc::as_ptr(&channel.inner) as usize;
    if let Some(reachable) = search.send_channel_memo.get(&identity) {
        return *reachable;
    }
    if !search.send_channel_visiting.insert(identity) {
        return false;
    }
    search.channel_expansions += 1;

    let mut reachable = channel.is_ready_for_scheduler_send();
    if !reachable {
        #[cfg(test)]
        AFTER_TASK_GROUP_SEND_REACHABILITY_INITIAL_CHECK_HOOK.with(|slot| {
            if let Some(hook) = slot.borrow_mut().take() {
                hook();
            }
        });
        let mut seen = HashSet::new();
        reachable =
            reachable_channel_candidate(channel.registered_receiver_tasks(), search, &mut seen)
                || reachable_channel_candidate(
                    channel.registered_task_handles(),
                    search,
                    &mut seen,
                );
        if !reachable {
            // A completing receiver may have freed capacity between the
            // initial state read and the weak-owner traversal.
            reachable = channel.is_ready_for_scheduler_send();
        }
    }

    search.send_channel_visiting.remove(&identity);
    search.send_channel_memo.insert(identity, reachable);
    reachable
}

impl TaskValue {
    fn subscribe_reactor_completion(&self, subscription: &ReactorSubscription) {
        subscribe_reactor_target(&self.inner.completion_reactor_subscribers, subscription);
    }

    fn unsubscribe_reactor_completion(&self, subscription: &ReactorSubscription) {
        unsubscribe_reactor_target(&self.inner.completion_reactor_subscribers, subscription);
    }

    pub fn runtime_type_name(&self) -> Option<String> {
        self.inner.runtime_type_name.get()
    }

    pub fn set_runtime_type_name(&self, runtime_type_name: &RuntimeName) {
        self.inner.runtime_type_name.set(runtime_type_name);
    }

    /// Whether the last name set was `name` itself. Takes no lock.
    pub(crate) fn is_named(&self, name: &RuntimeName) -> bool {
        self.inner.runtime_type_name.is(name)
    }

    fn register_group_failure_wake_flag(&self, flag: Arc<RuntimeWakeSignal>) {
        let mut flags = lock_mutex(&self.inner.group_failure_wake_flags);
        flags.add(&flag);
        drop(flags);
        if self.unobserved_error().is_some() {
            flag.store(true, Ordering::SeqCst);
            notify_runtime_scheduler_if_started();
        }
    }

    fn register_group_completion_wake_flag(&self, flag: Arc<RuntimeWakeSignal>) {
        let mut flags = lock_mutex(&self.inner.group_completion_wake_flags);
        flags.add(&flag);
        drop(flags);
        if self.is_completed() {
            flag.store(true, Ordering::SeqCst);
            notify_runtime_scheduler_if_started();
        }
    }

    fn observe_result(&self, result: &TaskExecutionResult) {
        if matches!(result, TaskExecutionResult::Ready(Err(_))) {
            self.inner.observed_failure.store(true, Ordering::SeqCst);
        }
    }

    pub fn claim_result_observation(&self) -> Result<()> {
        if self.inner.result_is_repeatable {
            return Ok(());
        }
        self.inner
            .result_observation_claimed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| {
                Diagnostic::coded(
                    "AU4001",
                    "task result has already been observed; non-repeatable task results allow exactly one observing attempt",
                )
            })
    }

    pub fn completed_result(&self) -> Option<TaskExecutionResult> {
        let state = lock_mutex(&self.inner.handle);
        match &*state {
            TaskHandle::Completed(result) => Some(result.clone()),
            TaskHandle::Running => None,
        }
    }

    /// Whether the task has ended, without a copy of its result or a
    /// wait for its lock.
    pub fn is_completed(&self) -> bool {
        self.inner.completed.load(Ordering::SeqCst)
    }

    pub fn completed_result_observed(&self) -> Option<TaskExecutionResult> {
        let result = self.completed_result()?;
        self.observe_result(&result);
        if let TaskExecutionResult::Ready(Ok(value)) = &result {
            register_current_task_queue_handles(value);
        }
        Some(result)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn from_handle(handle: thread::JoinHandle<std::result::Result<Value, Diagnostic>>) -> Self {
        Self::from_handle_with_result_repeatability(handle, true)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn from_handle_with_result_repeatability(
        handle: thread::JoinHandle<std::result::Result<Value, Diagnostic>>,
        result_is_repeatable: bool,
    ) -> Self {
        let inner = Arc::new(TaskState {
            handle: Mutex::new(TaskHandle::Running),
            completed: AtomicBool::new(false),
            lightweight: false,
            result_is_repeatable,
            result_observation_claimed: AtomicBool::new(false),
            waits_without_deadline: AtomicBool::new(false),
            current_wait: Mutex::new(None),
            join_dependencies: Mutex::new(None),
            observed_failure: AtomicBool::new(false),
            completion_reactor_subscribers: Mutex::new(IdHashMap::default()),
            group_failure_wake_flags: Mutex::new(GroupWakeFlags::default()),
            group_completion_wake_flags: Mutex::new(GroupWakeFlags::default()),
            runtime_type_name: HeldTypeName::default(),
        });
        let state = inner.clone();
        thread::spawn(move || {
            let result = match handle.join() {
                Ok(result) => TaskExecutionResult::Ready(result),
                Err(_) => TaskExecutionResult::Ready(Err(Diagnostic::new("spawned task panicked"))),
            };
            let failed = matches!(result, TaskExecutionResult::Ready(Err(_)));
            let mut task_state = lock_mutex(&state.handle);
            *task_state = TaskHandle::Completed(result);
            state.completed.store(true, Ordering::SeqCst);
            drop(task_state);
            wake_reactor_subscribers(&state.completion_reactor_subscribers);
            if failed {
                notify_group_failure_wake_flags(&state);
            }
            notify_group_completion_wake_flags(&state);
            notify_runtime_scheduler_if_started();
        });
        Self { inner }
    }

    pub fn wait_result_with_cancellation(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<TaskWaitStatus> {
        Ok(match self.wait_until_completed(timeout, cancellation)? {
            RuntimeSchedulerWakeReason::TimedOut => TaskWaitStatus::TimedOut,
            RuntimeSchedulerWakeReason::Cancelled => TaskWaitStatus::Cancelled,
            RuntimeSchedulerWakeReason::Ready => match self.completed_result() {
                Some(TaskExecutionResult::Ready(result)) => TaskWaitStatus::Ready(result),
                Some(TaskExecutionResult::Cancelled) => TaskWaitStatus::Cancelled,
                None => unreachable!("a completed task keeps its result"),
            },
        })
    }

    /// Waits for the task to end and leaves its result where it is.
    /// `Ready` says that it has ended, also when it was cancelled.
    pub(crate) fn wait_until_completed(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<RuntimeSchedulerWakeReason> {
        let deadline = deadline_from_timeout_labeled(timeout, "task result timeout")?;
        loop {
            if self.is_completed() {
                return Ok(RuntimeSchedulerWakeReason::Ready);
            }

            match wait_for_runtime_scheduler(
                Vec::new(),
                false,
                Vec::new(),
                vec![self.clone()],
                deadline,
                cancellation,
            ) {
                RuntimeSchedulerWakeReason::Ready => {}
                reason => return Ok(reason),
            }
        }
    }

    pub fn wait_result_with_cancellation_observed(
        &self,
        timeout: Option<StdDuration>,
        cancellation: Option<&CancellationContext>,
    ) -> io::Result<TaskWaitStatus> {
        let status = self.wait_result_with_cancellation(timeout, cancellation)?;
        if let TaskWaitStatus::Ready(result) = &status {
            match result {
                Ok(value) => register_current_task_queue_handles(value),
                Err(_) => self.inner.observed_failure.store(true, Ordering::SeqCst),
            }
        }
        Ok(status)
    }

    pub fn unobserved_error(&self) -> Option<Diagnostic> {
        if self.inner.observed_failure.load(Ordering::SeqCst) {
            return None;
        }
        if !self.is_completed() {
            return None;
        }
        match &*lock_mutex(&self.inner.handle) {
            TaskHandle::Completed(TaskExecutionResult::Ready(Err(error))) => Some(error.clone()),
            _ => None,
        }
    }

    pub fn waits_without_deadline(&self) -> bool {
        if self.is_completed() || !self.inner.lightweight {
            return false;
        }
        self.inner.waits_without_deadline.load(Ordering::SeqCst)
    }

    fn unbounded_wait_has_reachable_waker(&self) -> bool {
        self.unbounded_wait_reachability().0
    }

    fn unbounded_wait_reachability(&self) -> (bool, usize) {
        let mut search = TaskReachabilitySearch::default();
        if let Some(task) = current_lightweight_task() {
            search
                .task_visiting
                .insert(Arc::as_ptr(&task.inner) as usize);
        }
        let reachable = self.can_make_reachable_progress(&mut search);
        (reachable, search.channel_expansions)
    }

    fn can_make_reachable_progress(&self, search: &mut TaskReachabilitySearch) -> bool {
        if self.is_completed() {
            return true;
        }

        let identity = Arc::as_ptr(&self.inner) as usize;
        if let Some(reachable) = search.task_memo.get(&identity) {
            return *reachable;
        }
        if !search.task_visiting.insert(identity) {
            return false;
        }

        let join_dependencies = lock_mutex(&self.inner.join_dependencies).clone();
        let reachable = if let Some(dependencies) = join_dependencies {
            dependencies.iter().any(|task| {
                task.upgrade()
                    .map(|inner| TaskValue { inner })
                    .is_some_and(|task| task.can_make_reachable_progress(search))
            })
        } else {
            let wait = lock_mutex(&self.inner.current_wait).clone();
            match wait {
                None => {
                    // A runnable task, including one which has not yet been
                    // admitted, can still execute code that wakes a peer.
                    true
                }
                Some(wait)
                    if wait.deadline.is_some()
                        || wait
                            .cancellation
                            .as_ref()
                            .is_some_and(CancellationContext::is_cancelled) =>
                {
                    true
                }
                Some(wait) => {
                    let queue_waker_is_reachable = wait.recv_channels.iter().any(|channel| {
                        channel
                            .upgrade()
                            .map(|inner| ChannelValue { inner })
                            .is_some_and(|channel| {
                                recv_channel_has_reachable_waker(
                                    &channel,
                                    wait.ignore_closed_recv_channels,
                                    search,
                                )
                            })
                    }) || wait.send_channels.iter().any(|channel| {
                        channel
                            .upgrade()
                            .map(|inner| ChannelValue { inner })
                            .is_some_and(|channel| {
                                send_channel_has_reachable_waker(&channel, search)
                            })
                    });
                    let task_waker_is_reachable = wait.task_waits.iter().any(|task| {
                        task.upgrade()
                            .map(|inner| TaskValue { inner })
                            .is_some_and(|task| task.can_make_reachable_progress(search))
                    });
                    queue_waker_is_reachable || task_waker_is_reachable
                }
            }
        };

        search.task_visiting.remove(&identity);
        search.task_memo.insert(identity, reachable);
        reachable
    }
}

pub fn claim_task_result_observations(tasks: &[TaskValue]) -> Result<()> {
    for task in tasks {
        task.claim_result_observation()?;
    }
    Ok(())
}

/// `member | None`, with the positions of `member` and of `None` in it.
/// Normalizing a union costs thousands of instructions, so helpers that
/// return an optional on every call go through [`optional_named`], which
/// keeps the union.
fn optional_union(member: aura_core::types::Type) -> (Arc<aura_core::types::Type>, usize, usize) {
    use aura_core::types::Type;
    let union_type = aura_core::types::optional_type(member);
    let Type::Union(union) = &union_type else {
        unreachable!("an optional union has two members");
    };
    let absent = union
        .members
        .iter()
        .position(|member| matches!(member, Type::Unit))
        .expect("an optional union has a None member");
    (Arc::new(union_type), 1 - absent, absent)
}

/// Wraps a present builtin optional result in the canonical `member | None`
/// union (ADR-0052). Both backends build the same runtime value.
pub fn optional_present(member: aura_core::types::Type, value: Value) -> Value {
    let (union_type, present, _) = optional_union(member);
    shared_union_value(union_type, present, value)
}

/// The absent builtin optional result: the `None` member of `member | None`.
pub fn optional_absent(member: aura_core::types::Type) -> Value {
    let (union_type, _, absent) = optional_union(member);
    shared_union_value(union_type, absent, Value::Unit)
}

/// `Some(value)` becomes the present member, `None` the absent member.
pub fn optional_value(member: aura_core::types::Type, value: Option<Value>) -> Value {
    match value {
        Some(value) => optional_present(member, value),
        None => optional_absent(member),
    }
}

/// `name | None` for a member type a static name spells, such as `int64`.
pub fn optional_named(name: &'static str, value: Option<Value>) -> Value {
    optional_kept(name, &|| aura_core::types::Type::named(name), value)
}

/// `member | None` for a member type that `key` names once and for all, as
/// `"(str, str)"` names the pair `split_once` returns. Helpers return these
/// on every call, so each thread keeps them by key and neither builds nor
/// compares a member type to find one.
pub fn optional_kept(
    key: &'static str,
    member: &dyn Fn() -> aura_core::types::Type,
    value: Option<Value>,
) -> Value {
    type Kept = (&'static str, Arc<aura_core::types::Type>, usize, usize);
    thread_local! {
        static KEPT_OPTIONALS: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
    }
    let found = KEPT_OPTIONALS.with_borrow(|unions| {
        unions
            .iter()
            // A key is a literal, so the same key is most often the same
            // address.
            .find(|(known, ..)| std::ptr::eq(*known, key) || *known == key)
            .map(|(_, union_type, present, absent)| (Arc::clone(union_type), *present, *absent))
    });
    let (union_type, present, absent) = found.unwrap_or_else(|| {
        let made = optional_union(member());
        KEPT_OPTIONALS
            .with_borrow_mut(|unions| unions.push((key, Arc::clone(&made.0), made.1, made.2)));
        made
    });
    match value {
        Some(value) => shared_union_value(union_type, present, value),
        None => shared_union_value(union_type, absent, Value::Unit),
    }
}

/// `str | None` from an optional Rust string.
pub fn optional_str_value(value: Option<String>) -> Value {
    optional_named("str", value.map(Value::string))
}

/// `list[uint8] | None` from an optional already-built byte list value.
pub fn optional_bytes_value(value: Option<Value>) -> Value {
    optional_value(
        aura_core::types::Type::Named(
            "list".to_string(),
            vec![aura_core::types::Type::named("uint8")],
        ),
        value,
    )
}

/// The present member type of a `json.into_*` result.
pub fn json_into_member_type(expected: &str) -> aura_core::types::Type {
    use aura_core::types::Type;
    let text = Type::named("str");
    let value = Type::named("json.Value");
    let list_name = "list".to_string();
    let dict_name = "dict".to_string();
    match expected {
        "String" => text,
        "Array" => Type::Named(list_name, vec![value]),
        _ => Type::Named(dict_name, vec![text, value]),
    }
}

pub fn lookup_found(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Lookup"),
        variant_name: RuntimeName::from_static("Found"),
        payloads: vec![value].into(),
    })
}

pub fn lookup_missing() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Lookup"),
        variant_name: RuntimeName::from_static("Missing"),
        payloads: Vec::new().into(),
    })
}

pub fn poll_ready(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Poll"),
        variant_name: RuntimeName::from_static("Ready"),
        payloads: vec![value].into(),
    })
}

pub fn poll_unavailable() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Poll"),
        variant_name: RuntimeName::from_static("Unavailable"),
        payloads: Vec::new().into(),
    })
}

pub fn recv_for_task_group_iteration(
    channel: &ChannelValue,
    cancellation: &CancellationContext,
    group: &TaskGroupValue,
) -> RecvValueResult {
    loop {
        match channel.try_recv() {
            TryRecvResult::Value(value) => {
                if channel.has_pending_values() {
                    yield_after_receive(channel);
                }
                return RecvValueResult::Value(value);
            }
            TryRecvResult::Closed => return RecvValueResult::Closed,
            TryRecvResult::Empty => {}
        }
        // Cancellation is an observable abnormal exit from receive-based task-group
        // iteration.  It must win over the vacuous "all tasks completed" state of
        // an empty group; otherwise cancelling an empty group is misreported as
        // ordinary iteration exhaustion.
        if cancellation.is_cancelled() || group.is_cancelled() || group.has_unobserved_error() {
            return RecvValueResult::Cancelled;
        }
        if group.all_registered_tasks_completed() {
            // The last producer may have sent between the empty receive
            // above and its completion. Drain its final items first.
            if channel.has_pending_values() {
                continue;
            }
            return RecvValueResult::Closed;
        }
        let wait_cancellation = cancellation.merged(&group.queue_iteration_signal());
        match wait_for_runtime_scheduler(
            vec![channel.clone()],
            false,
            Vec::new(),
            Vec::new(),
            None,
            Some(&wait_cancellation),
        ) {
            RuntimeSchedulerWakeReason::Ready => {}
            RuntimeSchedulerWakeReason::Cancelled => {
                if cancellation.is_cancelled()
                    || group.is_cancelled()
                    || group.has_unobserved_error()
                {
                    return RecvValueResult::Cancelled;
                }
                group.clear_failure_wake_if_no_unobserved_error();
                group.clear_completion_wake_if_tasks_still_running();
            }
            RuntimeSchedulerWakeReason::TimedOut => return RecvValueResult::TimedOut,
        }
    }
}

pub fn recv_for_registered_producers_iteration(
    channel: &ChannelValue,
    cancellation: &CancellationContext,
) -> RecvValueResult {
    let mut producers_finished = false;
    loop {
        match channel.try_recv() {
            TryRecvResult::Value(value) => {
                if channel.has_pending_values() {
                    yield_after_receive(channel);
                }
                return RecvValueResult::Value(value);
            }
            TryRecvResult::Closed => return RecvValueResult::Closed,
            TryRecvResult::Empty if producers_finished => return RecvValueResult::Closed,
            TryRecvResult::Empty => {}
        }
        let running_producers = channel
            .registered_producer_tasks()
            .into_iter()
            .filter(|task| !task.is_completed())
            .collect::<Vec<_>>();
        if running_producers.is_empty() {
            // A producer can send its last item and finish between the
            // receive above and this check, so receive once more before
            // reporting the end.
            producers_finished = true;
            continue;
        }
        match wait_for_runtime_scheduler(
            vec![channel.clone()],
            false,
            Vec::new(),
            running_producers,
            None,
            Some(cancellation),
        ) {
            RuntimeSchedulerWakeReason::Ready => {}
            RuntimeSchedulerWakeReason::Cancelled => return RecvValueResult::Cancelled,
            RuntimeSchedulerWakeReason::TimedOut => return RecvValueResult::TimedOut,
        }
    }
}

struct TaskGroupJoinReachabilityGuard {
    state: Option<Arc<TaskState>>,
    previous: Option<Vec<Weak<TaskState>>>,
}

impl TaskGroupJoinReachabilityGuard {
    fn enter(tasks: &[TaskValue]) -> Self {
        let state = (!tasks.is_empty())
            .then(current_lightweight_task)
            .flatten()
            .map(|task| task.inner);
        let previous = state.as_ref().and_then(|state| {
            lock_mutex(&state.join_dependencies).replace(
                tasks
                    .iter()
                    .map(|task| Arc::downgrade(&task.inner))
                    .collect(),
            )
        });
        Self { state, previous }
    }
}

impl Drop for TaskGroupJoinReachabilityGuard {
    fn drop(&mut self) {
        if let Some(state) = &self.state {
            *lock_mutex(&state.join_dependencies) = self.previous.take();
        }
    }
}

pub fn task_group_cleanup_should_cancel(
    tasks: &[TaskValue],
    cancellation: &CancellationContext,
) -> bool {
    if tasks.iter().all(TaskValue::is_completed) {
        return false;
    }
    let _join_reachability = TaskGroupJoinReachabilityGuard::enter(tasks);
    loop {
        let mut saw_incomplete_task = false;
        for task in tasks {
            match task
                .wait_until_completed(Some(TASK_GROUP_CLEANUP_PROBE_TIMEOUT), Some(cancellation))
            {
                Ok(RuntimeSchedulerWakeReason::Ready | RuntimeSchedulerWakeReason::Cancelled) => {}
                Ok(RuntimeSchedulerWakeReason::TimedOut) => {
                    if task.waits_without_deadline() && !task.unbounded_wait_has_reachable_waker() {
                        return true;
                    }
                    if !task.is_completed() {
                        saw_incomplete_task = true;
                    }
                }
                Err(_) => return true,
            }
        }

        if !saw_incomplete_task {
            return false;
        }
    }
}

/// The runtime name of the class `Trap` of the builtin `control` module.
pub const RECOVERED_TRAP_CLASS: &str = "control.Trap";

/// The `control.Trap` that `control.recover` returns for `trap`
/// (ADR-0104): its code, message, path, line, column, and call chain,
/// innermost first. The fields are those `std/control.au` declares.
pub fn recovered_trap_value(trap: Diagnostic) -> Value {
    deferred_recovered_trap_value(move || trap)
}

pub(crate) fn deferred_recovered_trap_value(
    diagnostic: impl FnOnce() -> Diagnostic + Send + Sync + 'static,
) -> Value {
    Value::Instance(InstanceValue {
        class_name: RuntimeName::from_static(RECOVERED_TRAP_CLASS),
        fields: InstanceFields::Recovered(Arc::new(RecoveredTrapFields {
            fields: LazyLock::new(Box::new(move || recovered_trap_fields(diagnostic()))),
        })),
    })
}

fn recovered_trap_fields(mut trap: Diagnostic) -> BTreeMap<String, Value> {
    let path = trap
        .call_frames
        .first_mut()
        .and_then(|frame| frame.span.path.take())
        .or_else(|| trap.render_path.take())
        .unwrap_or_default();
    let (line, column) = trap.span.map_or((0, 0), |span| {
        (span.line as i64, span.written().column as i64)
    });
    let gap = trap.omitted_call_frames;
    let mut frames = Vec::with_capacity(trap.call_frames.len() + usize::from(gap.is_some()));
    for (index, frame) in trap.call_frames.iter().enumerate() {
        if let Some((before, omitted)) = gap {
            if index == before && omitted > 0 {
                frames.push(Value::string(format!("... {omitted} more calls ...")));
            }
        }
        frames.push(Value::string(format!(
            "{} at {}:{}",
            frame.function,
            frame.span.start.line,
            frame.span.start.written().column
        )));
    }
    BTreeMap::from([
        ("code".to_string(), Value::string(trap.code)),
        ("message".to_string(), Value::string(trap.message)),
        ("path".to_string(), Value::string(path)),
        ("line".to_string(), Value::Int(IntegerValue::from_i64(line))),
        (
            "column".to_string(),
            Value::Int(IntegerValue::from_i64(column)),
        ),
        (
            "frames".to_string(),
            Value::Vec(VecValue {
                element_type: SharedType::named("str"),
                elements: frames.into(),
                str_view: Default::default(),
            }),
        ),
    ])
}

pub fn result_ok(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Result"),
        variant_name: RuntimeName::from_static("Ok"),
        payloads: vec![value].into(),
    })
}

pub fn result_err(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Result"),
        variant_name: RuntimeName::from_static("Err"),
        payloads: vec![value].into(),
    })
}

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    static BYTES_RUNTIME_ALLOCATION_BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
    static BYTES_RUNTIME_ENCODED_INPUT_LEN_OVERRIDE: Cell<Option<usize>> = const { Cell::new(None) };
}

#[cfg(any(test, feature = "test-support"))]
struct BytesRuntimeAllocationBudgetGuard(Option<usize>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for BytesRuntimeAllocationBudgetGuard {
    fn drop(&mut self) {
        BYTES_RUNTIME_ALLOCATION_BUDGET.with(|budget| budget.set(self.0));
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn with_bytes_runtime_allocation_budget<T>(
    successful_allocations: usize,
    operation: impl FnOnce() -> T,
) -> T {
    let previous =
        BYTES_RUNTIME_ALLOCATION_BUDGET.with(|budget| budget.replace(Some(successful_allocations)));
    let _guard = BytesRuntimeAllocationBudgetGuard(previous);
    operation()
}

#[cfg(any(test, feature = "test-support"))]
struct BytesRuntimeEncodedInputLenGuard(Option<usize>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for BytesRuntimeEncodedInputLenGuard {
    fn drop(&mut self) {
        BYTES_RUNTIME_ENCODED_INPUT_LEN_OVERRIDE.with(|length| length.set(self.0));
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn with_bytes_runtime_encoded_input_len_for_test<T>(
    input_len: usize,
    operation: impl FnOnce() -> T,
) -> T {
    let previous =
        BYTES_RUNTIME_ENCODED_INPUT_LEN_OVERRIDE.with(|length| length.replace(Some(input_len)));
    let _guard = BytesRuntimeEncodedInputLenGuard(previous);
    operation()
}

fn bytes_runtime_allocation_error() -> Diagnostic {
    Diagnostic::coded(
        "AU4005",
        "memory allocation failed while materializing byte data",
    )
}

fn bytes_runtime_allocation_checkpoint() -> Result<()> {
    #[cfg(any(test, feature = "test-support"))]
    {
        let injected_failure = BYTES_RUNTIME_ALLOCATION_BUDGET.with(|budget| match budget.get() {
            Some(0) => true,
            Some(remaining) => {
                budget.set(Some(remaining - 1));
                false
            }
            None => false,
        });
        if injected_failure {
            return Err(bytes_runtime_allocation_error());
        }
    }
    Ok(())
}

fn bytes_runtime_try_reserve<T>(values: &mut Vec<T>, additional: usize) -> Result<()> {
    if additional == 0 {
        return Ok(());
    }
    bytes_runtime_allocation_checkpoint()?;
    values
        .try_reserve(additional)
        .map_err(|_| bytes_runtime_allocation_error())
}

fn bytes_runtime_owned_string(value: &str) -> Result<String> {
    let mut owned = String::new();
    if !value.is_empty() {
        bytes_runtime_allocation_checkpoint()?;
        owned
            .try_reserve(value.len())
            .map_err(|_| bytes_runtime_allocation_error())?;
        owned.push_str(value);
    }
    Ok(owned)
}

fn exact_runtime_uint8(value: &Value) -> Option<u8> {
    let Value::Int(value) = value else {
        return None;
    };
    if value.runtime_kind() != Some(IntegerKind::Uint8) {
        return None;
    }
    value.as_i128().and_then(|value| u8::try_from(value).ok())
}

fn runtime_uint8_elements<'a>(value: &'a Value, call: &str) -> Result<&'a ListElements> {
    let Value::Vec(value) = value else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{call}` expects a runtime `list[uint8]` value"),
        ));
    };
    // Unboxed `uint8` elements are exact bytes by construction.
    if !matches!(
        &*value.element_type,
        Type::Named(name, arguments) if name == "uint8" && arguments.is_empty()
    ) || (value.elements.as_uint8().is_none()
        && value
            .elements
            .iter()
            .any(|value| exact_runtime_uint8(&value).is_none()))
    {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{call}` expects an exact runtime `list[uint8]` value"),
        ));
    }
    Ok(&value.elements)
}

fn host_bytes_from_runtime_elements(elements: &ListElements) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes_runtime_try_reserve(&mut bytes, elements.len())?;
    match elements.as_uint8() {
        Some(unboxed) => bytes.extend_from_slice(unboxed),
        None => bytes.extend(
            elements
                .iter()
                .map(|value| exact_runtime_uint8(&value).expect("runtime bytes were validated")),
        ),
    }
    Ok(bytes)
}

pub fn host_bytes_from_runtime(value: &Value, call: &str) -> Result<Vec<u8>> {
    host_bytes_from_runtime_elements(runtime_uint8_elements(value, call)?)
}

fn runtime_utf8_error_index(bytes: impl IntoIterator<Item = u8>) -> Option<usize> {
    let mut bytes = bytes.into_iter();
    let mut index = 0;

    while let Some(first) = bytes.next() {
        let sequence_start = index;
        index += 1;
        let (sequence_len, second_min, second_max) = match first {
            0x00..=0x7f => continue,
            0xc2..=0xdf => (2, 0x80, 0xbf),
            0xe0 => (3, 0xa0, 0xbf),
            0xe1..=0xec | 0xee..=0xef => (3, 0x80, 0xbf),
            0xed => (3, 0x80, 0x9f),
            0xf0 => (4, 0x90, 0xbf),
            0xf1..=0xf3 => (4, 0x80, 0xbf),
            0xf4 => (4, 0x80, 0x8f),
            _ => return Some(sequence_start),
        };

        let Some(second) = bytes.next() else {
            return Some(sequence_start);
        };
        index += 1;
        if !(second_min..=second_max).contains(&second) {
            return Some(sequence_start);
        }
        for _ in 2..sequence_len {
            let Some(continuation) = bytes.next() else {
                return Some(sequence_start);
            };
            index += 1;
            if !(0x80..=0xbf).contains(&continuation) {
                return Some(sequence_start);
            }
        }
    }
    None
}

fn bytes_runtime_encoded_input_len(actual: usize) -> usize {
    #[cfg(test)]
    if let Some(overridden) = BYTES_RUNTIME_ENCODED_INPUT_LEN_OVERRIDE.with(|length| length.get()) {
        return overridden;
    }
    actual
}

fn preflight_runtime_bytes_encoder<'a>(
    value: &'a Value,
    call: &str,
    encoded_len: fn(usize) -> std::result::Result<usize, BytesResourceError>,
) -> Result<&'a ListElements> {
    let elements = runtime_uint8_elements(value, call)?;
    encoded_len(bytes_runtime_encoded_input_len(elements.len()))
        .map_err(bytes_resource_error_to_diagnostic)?;
    Ok(elements)
}

pub fn bytes_resource_error_to_diagnostic(error: BytesResourceError) -> Diagnostic {
    Diagnostic::coded("AU4005", error.to_string())
}

pub fn runtime_bytes_from_host(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > bytes_codec::MAX_CODEC_OUTPUT_LEN {
        return Err(bytes_resource_error_to_diagnostic(
            BytesResourceError::OutputTooLarge {
                maximum: bytes_codec::MAX_CODEC_OUTPUT_LEN,
            },
        ));
    }

    let mut elements = Vec::new();
    bytes_runtime_try_reserve(&mut elements, bytes.len())?;
    elements.extend_from_slice(bytes);
    Ok(Value::Vec(VecValue {
        element_type: SharedType::from(Type::Named(
            bytes_runtime_owned_string("uint8")?,
            Vec::new(),
        )),
        elements: ListElements::from_uint8(elements),
        str_view: Default::default(),
    }))
}

fn bytes_runtime_single_payload(value: Value) -> Result<Vec<Value>> {
    let mut payloads = Vec::new();
    bytes_runtime_try_reserve(&mut payloads, 1)?;
    payloads.push(value);
    Ok(payloads)
}

fn bytes_runtime_enum_value(
    enum_name: &'static str,
    variant_name: &'static str,
    payloads: Vec<Value>,
) -> Result<Value> {
    Ok(Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static(enum_name),
        variant_name: RuntimeName::from_static(variant_name),
        payloads: payloads.into(),
    }))
}

fn bytes_runtime_result(variant_name: &'static str, value: Value) -> Result<Value> {
    bytes_runtime_enum_value("Result", variant_name, bytes_runtime_single_payload(value)?)
}

fn bytes_error_index(value: usize) -> Result<Value> {
    let value = i32::try_from(value).map_err(|_| {
        Diagnostic::coded(
            "AU4005",
            "byte-codec error metadata exceeds the `bytes.Error` int32 payload range",
        )
    })?;
    Ok(Value::Int(IntegerValue::from_i32(value)))
}

fn bytes_data_error_to_runtime(error: BytesDataError) -> Result<Value> {
    let (variant_name, payloads) = match error {
        BytesDataError::InvalidUtf8 { index } => (
            "InvalidUtf8",
            bytes_runtime_single_payload(bytes_error_index(index)?)?,
        ),
        BytesDataError::InvalidHexLength { length } => (
            "InvalidHexLength",
            bytes_runtime_single_payload(bytes_error_index(length)?)?,
        ),
        BytesDataError::InvalidHexDigit { index, byte } => {
            let mut payloads = Vec::new();
            bytes_runtime_try_reserve(&mut payloads, 2)?;
            payloads.push(bytes_error_index(index)?);
            payloads.push(Value::Int(
                IntegerValue::from_typed_unsigned(u128::from(byte), IntegerKind::Uint8)
                    .expect("every byte error payload fits uint8"),
            ));
            ("InvalidHexDigit", payloads)
        }
        BytesDataError::InvalidBase64 { index } => (
            "InvalidBase64",
            bytes_runtime_single_payload(bytes_error_index(index)?)?,
        ),
    };
    bytes_runtime_enum_value("bytes.Error", variant_name, payloads)
}

pub fn bytes_codec_error_to_result(error: BytesCodecError) -> Result<Value> {
    match error {
        BytesCodecError::Data(error) => {
            bytes_runtime_result("Err", bytes_data_error_to_runtime(error)?)
        }
        BytesCodecError::Resource(error) => Err(bytes_resource_error_to_diagnostic(error)),
    }
}

fn bytes_resource_only<T>(
    result: std::result::Result<T, BytesCodecError>,
    call: &str,
) -> Result<T> {
    match result {
        Ok(value) => Ok(value),
        Err(BytesCodecError::Resource(error)) => Err(bytes_resource_error_to_diagnostic(error)),
        Err(BytesCodecError::Data(error)) => Err(Diagnostic::coded(
            "AU4001",
            format!("internal byte-codec data error in `{call}`: {error}"),
        )),
    }
}

fn host_string_value_ref<'a>(value: &'a Value, index: usize, call: &str) -> Result<&'a str> {
    match value {
        Value::String(value) => Ok(value),
        other => Err(Diagnostic::new(format!(
            "`{call}` expects argument {} to be `str`, found `{}`",
            index + 1,
            other.render()
        ))),
    }
}

fn bytes_host_builtin_name(name: &str) -> bool {
    matches!(
        name,
        "bytes::hex_encode"
            | "bytes::hex_decode"
            | "bytes::base64_encode"
            | "bytes::base64_decode"
            | "bytes::sha256"
            | "bytes::sha256_string"
            | "str.to_bytes"
            | "str.from_bytes"
    )
}

pub fn evaluate_string_to_bytes_host_ref(text: &str) -> Result<Value> {
    bytes_resource_only(bytes_codec::string_to_bytes(text), "str.to_bytes")
        .and_then(|bytes| runtime_bytes_from_host(&bytes))
}

pub fn evaluate_bytes_host_builtin_ref(name: &str, value: &Value) -> Option<Result<Value>> {
    if !bytes_host_builtin_name(name) {
        return None;
    }

    let evaluate: fn(&Value) -> Result<Value> = match name {
        "bytes::hex_encode" => host_builtins::host_bytes_hex_encode_ref,
        "bytes::hex_decode" => host_builtins::host_bytes_hex_decode_ref,
        "bytes::base64_encode" => host_builtins::host_bytes_base64_encode_ref,
        "bytes::base64_decode" => host_builtins::host_bytes_base64_decode_ref,
        "bytes::sha256" => host_builtins::host_bytes_sha256_ref,
        "bytes::sha256_string" => host_builtins::host_bytes_sha256_string_ref,
        "str.to_bytes" => host_builtins::host_str_to_bytes_ref,
        "str.from_bytes" => host_builtins::host_str_from_bytes_ref,
        _ => unreachable!("byte host builtin names were filtered above"),
    };
    Some(evaluate(value))
}

static HOST_MONOTONIC_EPOCH: OnceLock<Instant> = OnceLock::new();
static HOST_METRICS: OnceLock<Mutex<BTreeMap<String, i64>>> = OnceLock::new();

fn host_string_ref_arg<'a>(args: &'a [Value], index: usize, call: &str) -> Result<&'a str> {
    match args.get(index) {
        Some(Value::String(value)) => Ok(value),
        Some(other) => Err(Diagnostic::new(format!(
            "`{call}` expects argument {} to be `str`, found `{}`",
            index + 1,
            other.render()
        ))),
        None => Err(Diagnostic::new(format!(
            "`{call}` is missing argument {}",
            index + 1
        ))),
    }
}

fn host_string_arg(args: &[Value], index: usize, call: &str) -> Result<String> {
    Ok(host_string_ref_arg(args, index, call)?.to_owned())
}

fn host_string_map_arg(
    args: &[Value],
    index: usize,
    call: &str,
) -> Result<BTreeMap<String, String>> {
    let Some(Value::Map(map)) = args.get(index) else {
        return Err(Diagnostic::new(format!(
            "`{call}` expects argument {} to be `dict[str, str]`",
            index + 1
        )));
    };
    map.entries
        .iter()
        .map(|(key, value)| match (key, value) {
            (Value::String(key), Value::String(value)) => Ok((key.to_string(), value.to_string())),
            _ => Err(Diagnostic::new(format!(
                "`{call}` expects `dict[str, str]`"
            ))),
        })
        .collect()
}

fn host_string_map_value(entries: BTreeMap<String, String>) -> Value {
    Value::Map(MapValue {
        key_type: SharedType::named("str"),
        value_type: SharedType::named("str"),
        entries: entries
            .into_iter()
            .map(|(key, value)| (Value::String(key.into()), Value::String(value.into())))
            .collect(),
    })
}

pub fn host_process_args() -> Vec<String> {
    // A musl program's `main` is not Rust's, and Rust's standard library
    // learns the arguments of such a program only from glibc. The kernel
    // keeps them too.
    #[cfg(all(target_os = "linux", target_env = "musl"))]
    {
        if let Ok(command_line) = std::fs::read("/proc/self/cmdline") {
            return command_line_args(&command_line);
        }
        // A container or an early boot stage may have no `/proc`. The
        // arguments still sit on the program's first stack page.
        let environment = INITIAL_ENVIRONMENT.load(std::sync::atomic::Ordering::Relaxed);
        // SAFETY: the pointer was read from `environ` when the program
        // started, before anything could replace the kernel's array.
        if let Some(args) = unsafe { initial_stack_args(environment.cast_const()) } {
            return args;
        }
    }
    std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

#[cfg(all(target_os = "linux", target_env = "musl"))]
static INITIAL_ENVIRONMENT: std::sync::atomic::AtomicPtr<usize> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Keeps the environment array the kernel placed above the arguments, so
/// that `sys.args()` can find them without `/proc`. A compiled program
/// calls this first thing in `main`: a later `setenv` may move `environ`.
#[cfg(all(target_os = "linux", target_env = "musl"))]
pub fn remember_initial_environment() {
    extern "C" {
        static environ: *mut usize;
    }
    // SAFETY: `environ` is a plain pointer that libc set before `main`.
    let environment = unsafe { environ };
    let _ = INITIAL_ENVIRONMENT.compare_exchange(
        std::ptr::null_mut(),
        environment,
        std::sync::atomic::Ordering::Relaxed,
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// The arguments after the program name, read from the stack the kernel
/// built for the program: the argument count, a pointer for each argument,
/// a null word, and then the environment array.
///
/// Walks down from the environment array and stops at the word that holds
/// the number of pointers passed on the way. Returns `None` when the words
/// do not have that shape.
///
/// # Safety
///
/// `environment` must be null or the environment array of that first
/// stack, with every argument pointer naming a NUL-terminated string.
#[cfg_attr(not(all(target_os = "linux", target_env = "musl")), allow(dead_code))]
unsafe fn initial_stack_args(environment: *const usize) -> Option<Vec<String>> {
    // No address this low is mapped, so a smaller word is never a pointer.
    const LOWEST_ADDRESS: usize = 4096;
    if environment.is_null() || unsafe { *environment.sub(1) } != 0 {
        return None;
    }
    let mut count = 0usize;
    loop {
        let word = unsafe { *environment.sub(count + 2) };
        if word == count {
            break;
        }
        if word < LOWEST_ADDRESS {
            return None;
        }
        count += 1;
    }
    let arguments = unsafe { std::slice::from_raw_parts(environment.sub(count + 1), count) };
    Some(
        arguments
            .iter()
            .skip(1)
            .map(|argument| {
                unsafe { std::ffi::CStr::from_ptr(*argument as *const std::ffi::c_char) }
                    .to_string_lossy()
                    .into_owned()
            })
            .collect(),
    )
}

/// The arguments after the program name in the kernel's record of a
/// command line, where a NUL byte ends each argument.
#[cfg_attr(not(all(target_os = "linux", target_env = "musl")), allow(dead_code))]
fn command_line_args(command_line: &[u8]) -> Vec<String> {
    let command_line = command_line.strip_suffix(&[0]).unwrap_or(command_line);
    command_line
        .split(|byte| *byte == 0)
        .skip(1)
        .map(|argument| String::from_utf8_lossy(argument).into_owned())
        .collect()
}

fn host_expect_arity(name: &str, args: &[Value], expected: usize) -> Result<()> {
    if args.len() == expected {
        Ok(())
    } else {
        Err(Diagnostic::new(format!(
            "`{name}` expects {expected} arguments, found {}",
            args.len()
        )))
    }
}

fn host_millis_value(millis: u128, clock: &str) -> Result<Value> {
    let millis = match i64::try_from(millis) {
        Ok(millis) => millis,
        Err(_) => {
            return Err(Diagnostic::new(format!(
                "{clock} does not fit in Aura `int64`"
            )))
        }
    };
    Ok(Value::Int(IntegerValue::from_signed(i128::from(millis))))
}

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    static JSON_RUNTIME_ALLOCATION_BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
    static JSON_RUNTIME_NODE_LIMIT: Cell<Option<usize>> = const { Cell::new(None) };
    static JSON_RUNTIME_CONVERSION_ALLOCATION_BUDGET: Cell<Option<usize>> = const { Cell::new(None) };
    static JSON_CODEC_SOURCE_CLONE_COUNT: Cell<usize> = const { Cell::new(0) };
    static FAIL_NEXT_JSON_CODEC_SOURCE_CLONE: Cell<bool> = const { Cell::new(false) };
}

#[cfg(any(test, feature = "test-support"))]
struct JsonRuntimeAllocationBudgetGuard(Option<usize>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for JsonRuntimeAllocationBudgetGuard {
    fn drop(&mut self) {
        JSON_RUNTIME_ALLOCATION_BUDGET.with(|budget| budget.set(self.0));
    }
}

#[cfg(any(test, feature = "test-support"))]
struct JsonRuntimeNodeLimitGuard(Option<usize>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for JsonRuntimeNodeLimitGuard {
    fn drop(&mut self) {
        JSON_RUNTIME_NODE_LIMIT.with(|limit| limit.set(self.0));
    }
}

#[cfg(any(test, feature = "test-support"))]
struct JsonRuntimeConversionAllocationBudgetGuard(Option<usize>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for JsonRuntimeConversionAllocationBudgetGuard {
    fn drop(&mut self) {
        JSON_RUNTIME_CONVERSION_ALLOCATION_BUDGET.with(|budget| budget.set(self.0));
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn with_json_runtime_allocation_budget<T>(
    successful_allocations: usize,
    operation: impl FnOnce() -> T,
) -> T {
    let previous =
        JSON_RUNTIME_ALLOCATION_BUDGET.with(|budget| budget.replace(Some(successful_allocations)));
    let _guard = JsonRuntimeAllocationBudgetGuard(previous);
    operation()
}

#[cfg(any(test, feature = "test-support"))]
pub fn with_json_runtime_node_limit<T>(limit: usize, operation: impl FnOnce() -> T) -> T {
    let previous = JSON_RUNTIME_NODE_LIMIT.with(|current| current.replace(Some(limit)));
    let _guard = JsonRuntimeNodeLimitGuard(previous);
    operation()
}

#[cfg(any(test, feature = "test-support"))]
pub fn with_json_runtime_conversion_allocation_budget<T>(
    successful_allocations: usize,
    operation: impl FnOnce() -> T,
) -> T {
    let previous = JSON_RUNTIME_CONVERSION_ALLOCATION_BUDGET
        .with(|budget| budget.replace(Some(successful_allocations)));
    let _guard = JsonRuntimeConversionAllocationBudgetGuard(previous);
    operation()
}

fn json_runtime_node_limit() -> usize {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(limit) = JSON_RUNTIME_NODE_LIMIT.with(Cell::get) {
        return limit;
    }
    json_codec::MAX_JSON_VALUE_NODES
}

#[cfg(test)]
fn reset_json_codec_source_clone_count() {
    JSON_CODEC_SOURCE_CLONE_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
fn json_codec_source_clone_count() -> usize {
    JSON_CODEC_SOURCE_CLONE_COUNT.with(Cell::get)
}

#[cfg(test)]
fn fail_next_json_codec_source_clone() {
    FAIL_NEXT_JSON_CODEC_SOURCE_CLONE.with(|fail| fail.set(true));
}

#[derive(Debug)]
enum JsonCodecServiceError {
    Codec(JsonCodecError),
    Panicked(String),
}

pub struct JsonCodecReservation {
    pool: Arc<JsonCodecPool>,
    submitted: bool,
}

impl JsonCodecReservation {
    fn submit(mut self, job: JsonCodecJob) {
        self.submitted = true;
        self.pool.submit_reserved(job);
    }
}

impl Drop for JsonCodecReservation {
    fn drop(&mut self) {
        if !self.submitted {
            self.pool.release_reservation();
        }
    }
}

fn reserve_json_codec_slot(pool: &Arc<JsonCodecPool>) -> JsonCodecReservation {
    if with_current_lightweight_task_context(|_| ()).is_some() {
        while !pool.try_reserve() {
            match pool
                .availability_signal
                .recv_result_with_deadline(None, None)
            {
                RecvValueResult::Value(_) => {}
                RecvValueResult::Closed => {
                    unreachable!("the process-lifetime JSON codec service remains open")
                }
                RecvValueResult::Cancelled | RecvValueResult::TimedOut => {
                    unreachable!("JSON codec admission has no cancellation or deadline")
                }
            }
        }
    } else {
        pool.reserve_blocking();
    }
    JsonCodecReservation {
        pool: pool.clone(),
        submitted: false,
    }
}

fn prepare_json_codec_source_with_pool<F>(
    pool: &Arc<JsonCodecPool>,
    clone_source: F,
) -> Result<(String, JsonCodecReservation)>
where
    F: FnOnce() -> Result<String>,
{
    let reservation = reserve_json_codec_slot(pool);
    let source = clone_source()?;
    Ok((source, reservation))
}

pub fn prepare_json_codec_source<F>(clone_source: F) -> Result<(String, JsonCodecReservation)>
where
    F: FnOnce() -> Result<String>,
{
    prepare_json_codec_source_with_pool(json_codec_pool(), clone_source)
}

pub fn clone_json_codec_source(source: &str) -> Result<String> {
    #[cfg(any(test, feature = "test-support"))]
    JSON_CODEC_SOURCE_CLONE_COUNT.with(|count| count.set(count.get() + 1));
    #[cfg(any(test, feature = "test-support"))]
    if FAIL_NEXT_JSON_CODEC_SOURCE_CLONE.with(|fail| fail.replace(false)) {
        return Err(Diagnostic::coded(
            "AU4005",
            JsonCodecError::AllocationFailed.to_string(),
        ));
    }

    let mut owned = String::new();
    if !source.is_empty() {
        owned.try_reserve(source.len()).map_err(|_| {
            Diagnostic::coded("AU4005", JsonCodecError::AllocationFailed.to_string())
        })?;
        owned.push_str(source);
    }
    Ok(owned)
}

fn run_json_codec_operation_on_pool_with<F>(
    reservation: JsonCodecReservation,
    operation: F,
) -> std::result::Result<JsonValue, JsonCodecServiceError>
where
    F: FnOnce() -> std::result::Result<JsonValue, JsonCodecError> + Send + 'static,
{
    let completion = ChannelValue::host_completion();
    let result = Arc::new(Mutex::new(None));
    reservation.submit(JsonCodecJob {
        operation: Box::new(operation),
        result: result.clone(),
        completion: completion.clone(),
    });

    loop {
        match completion.recv_result_with_deadline(None, None) {
            RecvValueResult::Value(_) | RecvValueResult::Closed => {
                if let Some(outcome) = lock_mutex(&result).take() {
                    return outcome;
                }
            }
            RecvValueResult::Cancelled | RecvValueResult::TimedOut => {
                // JSON parse was synchronous before codec isolation. Defer task
                // cancellation until the admitted parse has completed, then let
                // the caller encounter cancellation at its next normal boundary.
                if let Some(outcome) = lock_mutex(&result).take() {
                    return outcome;
                }
                if yield_now_current_lightweight_task().is_none() {
                    thread::yield_now();
                }
            }
        }
    }
}

/// Parses `source` on the codec service. The worker builds the runtime
/// value and hands it over beside the job's own result.
fn run_json_codec_parse_on_pool(
    source: String,
    reservation: JsonCodecReservation,
) -> std::result::Result<ParsedJson, JsonCodecServiceError> {
    let hooked = json_runtime_conversion_hooked();
    let tape = json_tape_parse_limit(hooked);
    let parsed = Arc::new(Mutex::new(None));
    let output = parsed.clone();
    run_json_codec_operation_on_pool_with(reservation, move || {
        if let Some(max_nodes) = tape {
            if let Some(tape) =
                crate::json_tape::JsonTape::parse(&source, json_codec::MAX_JSON_DEPTH, max_nodes)
            {
                *lock_mutex(&output) = Some(ParsedJson::Tape(tape));
                return Ok(JsonValue::Null);
            }
        }
        *lock_mutex(&output) = Some(json_parse_runtime(&source, hooked)?);
        Ok(JsonValue::Null)
    })?;
    let parsed = lock_mutex(&parsed).take();
    Ok(parsed.expect("a successful codec parse leaves its value"))
}

fn json_runtime_node_limit_error(limit: usize) -> Diagnostic {
    Diagnostic::coded(
        "AU4005",
        JsonCodecError::MaterializationTooLarge { limit }.to_string(),
    )
}

fn consume_json_runtime_node(remaining: &mut usize, limit: usize) -> Result<()> {
    if *remaining == 0 {
        return Err(json_runtime_node_limit_error(limit));
    }
    *remaining -= 1;
    Ok(())
}

fn json_runtime_container_capacity(
    child_count: usize,
    remaining: usize,
    limit: usize,
) -> Result<usize> {
    if child_count <= remaining {
        Ok(child_count)
    } else {
        Err(json_runtime_node_limit_error(limit))
    }
}

fn json_parse_allocation_error() -> Diagnostic {
    Diagnostic::coded(
        "AU4005",
        "memory allocation failed while materializing parsed JSON",
    )
}

fn json_runtime_conversion_allocation_checkpoint() -> Result<()> {
    #[cfg(any(test, feature = "test-support"))]
    {
        let injected_failure =
            JSON_RUNTIME_CONVERSION_ALLOCATION_BUDGET.with(|budget| match budget.get() {
                Some(0) => true,
                Some(remaining) => {
                    budget.set(Some(remaining - 1));
                    false
                }
                None => false,
            });
        if injected_failure {
            return Err(Diagnostic::coded(
                "AU4005",
                "memory allocation failed while preparing JSON output",
            ));
        }
    }
    Ok(())
}

fn json_parse_allocation_checkpoint() -> Result<()> {
    #[cfg(any(test, feature = "test-support"))]
    {
        let injected_failure = JSON_RUNTIME_ALLOCATION_BUDGET.with(|budget| match budget.get() {
            Some(0) => true,
            Some(remaining) => {
                budget.set(Some(remaining - 1));
                false
            }
            None => false,
        });
        if injected_failure {
            return Err(json_parse_allocation_error());
        }
    }
    Ok(())
}

fn json_parse_try_reserve<T>(values: &mut Vec<T>, additional: usize) -> Result<()> {
    if additional == 0 {
        return Ok(());
    }
    json_parse_allocation_checkpoint()?;
    values
        .try_reserve(additional)
        .map_err(|_| json_parse_allocation_error())
}

fn json_parse_owned_string(value: &str) -> Result<String> {
    let mut owned = String::new();
    if !value.is_empty() {
        json_parse_allocation_checkpoint()?;
        owned
            .try_reserve(value.len())
            .map_err(|_| json_parse_allocation_error())?;
        owned.push_str(value);
    }
    Ok(owned)
}

fn json_runtime_type(name: &str) -> Result<Type> {
    Ok(Type::Named(json_parse_owned_string(name)?, Vec::new()))
}

fn json_runtime_single_payload(value: Value) -> Result<Vec<Value>> {
    let mut payloads = Vec::new();
    json_parse_try_reserve(&mut payloads, 1)?;
    payloads.push(value);
    Ok(payloads)
}

/// A value of a JSON-facing enum. The names are the runtime's own text, so
/// the value shares them and allocates nothing for them.
fn json_runtime_enum_value(
    enum_name: &'static str,
    variant_name: &'static str,
    payloads: Vec<Value>,
) -> Result<Value> {
    Ok(Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static(enum_name),
        variant_name: RuntimeName::from_static(variant_name),
        payloads: payloads.into(),
    }))
}

pub fn json_value_to_runtime(value: JsonValue) -> Result<Value> {
    enum MaterializationFrame {
        Array {
            remaining: std::vec::IntoIter<JsonValue>,
            elements: Vec<Value>,
        },
        Object {
            remaining: std::vec::IntoIter<(String, JsonValue)>,
            entries: Vec<(Value, Value)>,
            pending_key: Option<String>,
        },
    }

    let limit = json_runtime_node_limit();
    let mut remaining = limit;
    let mut frames = Vec::new();
    let mut next = Some(value);
    let mut completed = None;
    let mut materialized_nodes = 0usize;

    loop {
        if let Some(value) = next.take() {
            consume_json_runtime_node(&mut remaining, limit)?;
            materialized_nodes += 1;
            if materialized_nodes.is_multiple_of(1024) {
                let _ = yield_now_current_lightweight_task();
            }
            completed = match value {
                JsonValue::Null => Some(json_runtime_enum_value("json.Value", "Null", Vec::new())?),
                JsonValue::Bool(value) => Some(json_runtime_enum_value(
                    "json.Value",
                    "Bool",
                    json_runtime_single_payload(Value::Bool(value))?,
                )?),
                JsonValue::Int(value) => Some(json_runtime_enum_value(
                    "json.Value",
                    "Int",
                    json_runtime_single_payload(Value::Int(IntegerValue::from_i64(value)))?,
                )?),
                JsonValue::Float(value) => Some(json_runtime_enum_value(
                    "json.Value",
                    "Float",
                    json_runtime_single_payload(Value::Float(value))?,
                )?),
                JsonValue::String(value) => Some(json_runtime_enum_value(
                    "json.Value",
                    "String",
                    json_runtime_single_payload(Value::String(value.into()))?,
                )?),
                JsonValue::Array(values) => {
                    let capacity = json_runtime_container_capacity(values.len(), remaining, limit)?;
                    let mut elements = Vec::new();
                    json_parse_try_reserve(&mut elements, capacity)?;
                    json_parse_try_reserve(&mut frames, 1)?;
                    frames.push(MaterializationFrame::Array {
                        remaining: values.into_iter(),
                        elements,
                    });
                    None
                }
                JsonValue::Object(values) => {
                    let capacity = json_runtime_container_capacity(values.len(), remaining, limit)?;
                    let mut entries = Vec::new();
                    json_parse_try_reserve(&mut entries, capacity)?;
                    json_parse_try_reserve(&mut frames, 1)?;
                    frames.push(MaterializationFrame::Object {
                        remaining: values.into_iter(),
                        entries,
                        pending_key: None,
                    });
                    None
                }
            };
        } else {
            let frame = frames
                .pop()
                .expect("JSON materialization always has a pending frame");
            match frame {
                MaterializationFrame::Array {
                    mut remaining,
                    mut elements,
                } => {
                    if let Some(value) = completed.take() {
                        elements.push(value);
                    }
                    if let Some(value) = remaining.next() {
                        json_parse_try_reserve(&mut frames, 1)?;
                        frames.push(MaterializationFrame::Array {
                            remaining,
                            elements,
                        });
                        next = Some(value);
                    } else {
                        completed = Some(json_runtime_enum_value(
                            "json.Value",
                            "Array",
                            json_runtime_single_payload(Value::Vec(VecValue {
                                element_type: SharedType::from(json_runtime_type("json.Value")?),
                                elements: elements.into(),
                                str_view: Default::default(),
                            }))?,
                        )?);
                    }
                }
                MaterializationFrame::Object {
                    mut remaining,
                    mut entries,
                    mut pending_key,
                } => {
                    if let Some(value) = completed.take() {
                        entries.push((
                            Value::String(
                                pending_key
                                    .take()
                                    .expect("completed JSON object values always have a key")
                                    .into(),
                            ),
                            value,
                        ));
                    }
                    if let Some((key, value)) = remaining.next() {
                        json_parse_try_reserve(&mut frames, 1)?;
                        frames.push(MaterializationFrame::Object {
                            remaining,
                            entries,
                            pending_key: Some(key),
                        });
                        next = Some(value);
                    } else {
                        completed = Some(json_runtime_enum_value(
                            "json.Value",
                            "Object",
                            json_runtime_single_payload(Value::Map(MapValue {
                                key_type: json_runtime_type("str")?.into(),
                                value_type: json_runtime_type("json.Value")?.into(),
                                entries: entries.into(),
                            }))?,
                        )?);
                    }
                }
            }
        }

        if next.is_none() && frames.is_empty() {
            return Ok(completed.expect("completed JSON materialization has a value"));
        }
    }
}

/// A runtime `json.Value` a parse builds directly, with no [`JsonValue`]
/// tree between the text and the value.
struct RuntimeJson(Value);

impl RuntimeJson {
    /// A `json.Value` variant a parse builds, `slot` naming it in
    /// [`json_variant_index`]'s table.
    #[inline]
    fn variant_at(slot: usize, variant_name: &'static str, payload: Value) -> Self {
        let payloads = match crate::native_runtime::json_value_layout() {
            Some(layout) => {
                let built = match json_variant_index(layout, slot) {
                    Some(index) => TypedPayloads::from_value_at(layout, index, payload),
                    None => TypedPayloads::from_value(layout, variant_name, payload),
                };
                match built {
                    Ok(typed) => VariantPayloads::Typed(typed),
                    Err(payload) => vec![payload].into(),
                }
            }
            None => vec![payload].into(),
        };
        Self(Value::EnumVariant(EnumVariantValue {
            enum_name: RuntimeName::from_static("json.Value"),
            variant_name: RuntimeName::from_static(variant_name),
            payloads,
        }))
    }
}

impl json_codec::JsonTree for RuntimeJson {
    type Object = DictEntries;

    fn null() -> Self {
        Self(Value::EnumVariant(EnumVariantValue {
            enum_name: RuntimeName::from_static("json.Value"),
            variant_name: RuntimeName::from_static("Null"),
            payloads: Vec::new().into(),
        }))
    }

    fn boolean(value: bool) -> Self {
        Self::variant_at(0, "Bool", Value::Bool(value))
    }

    fn int(value: i64) -> Self {
        Self::variant_at(1, "Int", Value::Int(IntegerValue::from_i64(value)))
    }

    fn float(value: f64) -> Self {
        Self::variant_at(2, "Float", Value::Float(value))
    }

    fn string(value: &str) -> std::result::Result<Self, std::collections::TryReserveError> {
        Ok(Self::variant_at(3, "String", Value::String(value.into())))
    }

    fn array(values: Vec<Self>) -> Self {
        let elements: Vec<Value> = values.into_iter().map(|value| value.0).collect();
        Self::variant_at(
            4,
            "Array",
            Value::Vec(VecValue {
                element_type: SharedType::named("json.Value"),
                elements: elements.into(),
                str_view: Default::default(),
            }),
        )
    }

    fn object_with_capacity(
        capacity: usize,
    ) -> std::result::Result<DictEntries, std::collections::TryReserveError> {
        let mut entries = DictEntries::new();
        entries.try_reserve(capacity)?;
        Ok(entries)
    }

    fn object_insert(
        object: &mut DictEntries,
        key: String,
        value: Self,
    ) -> std::result::Result<(), std::collections::TryReserveError> {
        object.insert(Value::String(key.into()), value.0);
        Ok(())
    }

    fn object_insert_str(
        object: &mut DictEntries,
        key: &str,
        value: Self,
    ) -> std::result::Result<(), std::collections::TryReserveError> {
        object.insert(Value::String(key.into()), value.0);
        Ok(())
    }

    fn object(object: DictEntries) -> Self {
        Self::variant_at(
            5,
            "Object",
            Value::Map(MapValue {
                key_type: SharedType::named("str"),
                value_type: SharedType::named("json.Value"),
                entries: object,
            }),
        )
    }
}

/// Whether a test hook that the conversion from a [`JsonValue`] observes
/// is set, so a parse takes that path instead of building the runtime
/// value directly.
fn json_runtime_conversion_hooked() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    {
        JSON_RUNTIME_NODE_LIMIT.with(Cell::get).is_some()
            || JSON_RUNTIME_ALLOCATION_BUDGET.with(Cell::get).is_some()
    }
    #[cfg(not(any(test, feature = "test-support")))]
    false
}

/// What a parse built: the runtime `json.Value` itself, or, while a test
/// hook watches the conversion, the [`JsonValue`] tree to convert.
enum ParsedJson {
    Runtime(Value),
    Tree(JsonValue),
    /// A document kept as a tape (see [`crate::json_tape`]).
    Tape(Arc<crate::json_tape::JsonTape>),
}

/// The most values a parse keeps in a tape, when a parse keeps its
/// document in one: only for a program whose `json.Value` has its layout,
/// and while no test hook watches the conversion to a tree.
fn json_tape_parse_limit(hooked: bool) -> Option<usize> {
    (!hooked && crate::native_runtime::json_value_layout().is_some()).then(json_runtime_node_limit)
}

impl ParsedJson {
    fn into_runtime(self) -> Result<Value> {
        match self {
            Self::Runtime(value) => Ok(value),
            Self::Tape(tape) => Ok(crate::json_tape::JsonNode::root(tape).into_value()),
            Self::Tree(value) => json_value_to_runtime(value),
        }
    }
}

/// Parses `source` into a runtime `json.Value`, or into a tree when
/// `hooked` (see [`json_runtime_conversion_hooked`]), which the caller
/// reads on its own thread.
fn json_parse_runtime(
    source: &str,
    hooked: bool,
) -> std::result::Result<ParsedJson, JsonCodecError> {
    if hooked {
        return json_codec::parse(source).map(ParsedJson::Tree);
    }
    json_codec::parse_into::<RuntimeJson>(source).map(|value| ParsedJson::Runtime(value.0))
}

fn json_parse_success_value(value: ParsedJson) -> Result<Value> {
    let value = value.into_runtime()?;
    json_runtime_enum_value("Result", "Ok", json_runtime_single_payload(value)?)
}

fn json_parse_failure_value(error: JsonCodecError) -> Result<Value> {
    let error = json_parse_error_value(error)?;
    json_runtime_enum_value("Result", "Err", json_runtime_single_payload(error)?)
}

/// Parses on the caller's stack, preserving its resource budget. The compiler
/// provides a dedicated bounded-evaluation stack for this entry point.
pub fn json_parse_on_caller(source: &str) -> Result<Value> {
    json_parse_outcome_to_runtime(
        json_parse_runtime(source, false).map_err(JsonCodecServiceError::Codec),
    )
}

pub fn json_parse_owned_to_runtime(
    source: String,
    reservation: JsonCodecReservation,
) -> Result<Value> {
    json_parse_outcome_to_runtime(run_json_codec_parse_on_pool(source, reservation))
}

/// The longest source `json.parse` parses on the calling task.
pub const JSON_INLINE_PARSE_MAX_BYTES: usize = 16 * 1024;

/// The deepest nesting `json.parse` parses on the calling task. The
/// dependency's parser recurses once per level, so this bounds the stack
/// it takes from the caller (ADR-0032).
pub const JSON_INLINE_PARSE_MAX_DEPTH: usize = 8;

/// Parses `source` on the calling task when it is short and shallow, or
/// returns `None` to send it to the codec service. A handoff to the
/// service costs more than parsing a small document, and such a source
/// cannot recurse deep enough to threaten a task stack.
pub fn json_parse_inline(source: &str) -> Option<JsonInlineParse> {
    if source.len() > JSON_INLINE_PARSE_MAX_BYTES {
        return None;
    }
    let hooked = json_runtime_conversion_hooked();
    // The parse checks the nesting as it goes, so a source that parses is
    // not scanned for it first.
    let outcome = match panic::catch_unwind(AssertUnwindSafe(|| {
        json_parse_runtime_within_depth(source, hooked, JSON_INLINE_PARSE_MAX_DEPTH)
    })) {
        Ok(None) => return None,
        Ok(Some(parsed)) => parsed.map_err(JsonCodecServiceError::Codec),
        Err(payload) => Err(JsonCodecServiceError::Panicked(task_panic_message(
            &*payload,
        ))),
    };
    Some(JsonInlineParse(outcome))
}

/// [`json_parse_runtime`] of a source that nests at most `limit` levels,
/// or `None` when it nests deeper.
fn json_parse_runtime_within_depth(
    source: &str,
    hooked: bool,
    limit: usize,
) -> Option<std::result::Result<ParsedJson, JsonCodecError>> {
    if hooked {
        return json_codec::parse_into_within_depth::<JsonValue>(source, limit)
            .map(|parsed| parsed.map(ParsedJson::Tree));
    }
    if let Some(max_nodes) = json_tape_parse_limit(hooked) {
        if let Some(tape) = crate::json_tape::JsonTape::parse(source, limit, max_nodes) {
            return Some(Ok(ParsedJson::Tape(tape)));
        }
    }
    json_codec::parse_into_within_depth::<RuntimeJson>(source, limit)
        .map(|parsed| parsed.map(|value| ParsedJson::Runtime(value.0)))
}

/// A source [`json_parse_inline`] parsed on the calling task.
pub struct JsonInlineParse(std::result::Result<ParsedJson, JsonCodecServiceError>);

impl JsonInlineParse {
    /// The `Result[json.Value, json.Error]` the parse produced. Call it
    /// after any borrow of the source has ended: building a large tree
    /// yields to other tasks.
    pub fn into_runtime(self) -> Result<Value> {
        json_parse_outcome_to_runtime(self.0)
    }
}

fn json_parse_outcome_to_runtime(
    outcome: std::result::Result<ParsedJson, JsonCodecServiceError>,
) -> Result<Value> {
    match outcome {
        Ok(value) => json_parse_success_value(value),
        Err(JsonCodecServiceError::Codec(
            error @ JsonCodecError::MaterializationTooLarge { .. },
        ))
        | Err(JsonCodecServiceError::Codec(error @ JsonCodecError::AllocationFailed)) => {
            Err(Diagnostic::coded("AU4005", error.to_string()))
        }
        Err(JsonCodecServiceError::Codec(error)) => json_parse_failure_value(error),
        Err(JsonCodecServiceError::Panicked(message)) => Err(Diagnostic::coded(
            "AU4005",
            format!("JSON codec worker panicked: {message}"),
        )),
    }
}

#[cfg(test)]
pub fn json_parse_to_runtime(source: &str) -> Result<Value> {
    if let Some(parsed) = json_parse_inline(source) {
        return parsed.into_runtime();
    }
    let (source, reservation) = prepare_json_codec_source(|| clone_json_codec_source(source))?;
    json_parse_owned_to_runtime(source, reservation)
}

/// `json.dumps(value, indent)`: the text of a runtime `json.Value`.
pub fn json_dumps_runtime(value: &Value, indent: Option<i64>) -> Result<String> {
    if let Some(text) = json_dumps_runtime_direct(value, indent) {
        return Ok(text);
    }
    let value = runtime_value_to_json(value)?;
    json_codec::dumps(&value, indent).map_err(json_dump_error_to_diagnostic)
}

/// A node of a runtime `json.Value` that [`json_dumps_runtime_direct`]
/// writes.
enum RuntimeJsonNode<'a> {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(&'a str),
    Array(&'a ListElements),
    Object(&'a DictEntries),
    /// A value that lies in a parsed document's tape, written from it.
    Tape(&'a crate::json_tape::JsonNode),
}

/// `value` as a node [`runtime_value_to_json`] would convert without
/// error, or `None`.
fn runtime_json_node(value: &Value) -> Option<RuntimeJsonNode<'_>> {
    if let Value::EnumVariant(EnumVariantValue {
        payloads: VariantPayloads::Typed(typed),
        ..
    }) = value
    {
        if let Some(node) = typed_json_node(typed) {
            return node;
        }
    }
    let Value::EnumVariant(EnumVariantValue {
        enum_name,
        variant_name,
        payloads,
    }) = value
    else {
        return None;
    };
    if nominal_runtime_base_name(enum_name) != "json.Value" {
        return None;
    }
    let payloads: &[Value] = match payloads {
        VariantPayloads::Json(node) => return Some(RuntimeJsonNode::Tape(node)),
        VariantPayloads::Values(payloads) => payloads,
        // A variant in `json.Value`'s layout: a scalar is read out of the
        // block, and any other payload borrowed from its box.
        VariantPayloads::Typed(_) if payloads.len() == 1 => match payloads.get(0)? {
            Cow::Borrowed(payload) => std::slice::from_ref(payload),
            Cow::Owned(payload) => {
                return Some(match (variant_name.as_str(), payload) {
                    ("Bool", Value::Bool(value)) => RuntimeJsonNode::Bool(value),
                    ("Int", Value::Int(value)) if json_int_metadata_is_exact(&value) => {
                        RuntimeJsonNode::Int(i64::try_from(value.as_i128()?).ok()?)
                    }
                    ("Float", Value::Float(value)) if value.is_finite() => {
                        RuntimeJsonNode::Float(value)
                    }
                    _ => return None,
                })
            }
        },
        VariantPayloads::Typed(_) => &[],
    };
    Some(match (variant_name.as_str(), payloads) {
        ("Null", []) => RuntimeJsonNode::Null,
        ("Bool", [Value::Bool(value)]) => RuntimeJsonNode::Bool(*value),
        ("Int", [Value::Int(value)]) if json_int_metadata_is_exact(value) => {
            RuntimeJsonNode::Int(i64::try_from(value.as_i128()?).ok()?)
        }
        ("Float", [Value::Float(value)]) if value.is_finite() => RuntimeJsonNode::Float(*value),
        ("String", [Value::String(value)]) => RuntimeJsonNode::String(value),
        ("Array", [Value::Vec(values)]) if json_array_metadata_is_exact(values) => {
            RuntimeJsonNode::Array(&values.elements)
        }
        ("Object", [Value::Map(entries)]) if json_object_metadata_is_exact(entries) => {
            RuntimeJsonNode::Object(&entries.entries)
        }
        _ => return None,
    })
}

/// The kind of each variant of `json.Value`'s layout, by variant index.
#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonVariantKind {
    Null,
    Bool,
    Int,
    Float,
    String,
    Array,
    Object,
    Other,
}

/// The index in `layout`, `json.Value`'s layout, of the variant a parse
/// builds as `name`, looked up once per process.
#[inline]
fn json_variant_index(
    layout: &'static crate::native_runtime::EnumLayout,
    slot: usize,
) -> Option<usize> {
    const NAMES: [&str; 5] = ["Bool", "Int", "Float", "String", "Array"];
    static INDICES: OnceLock<(usize, [Option<usize>; 6])> = OnceLock::new();
    let (address, indices) = INDICES.get_or_init(|| {
        let mut indices = [None; 6];
        for (slot, wanted) in NAMES.iter().chain(["Object"].iter()).enumerate() {
            indices[slot] = layout.variant_index(wanted);
        }
        (std::ptr::from_ref(layout) as usize, indices)
    });
    if *address != std::ptr::from_ref(layout) as usize {
        return None;
    }
    *indices.get(slot)?
}

/// [`runtime_json_node`] of a variant kept in `json.Value`'s layout, read
/// by its variant's index instead of its names: `None` for a variant of
/// another layout, which takes the general path.
#[inline]
fn typed_json_node<'a>(typed: &'a TypedPayloads) -> Option<Option<RuntimeJsonNode<'a>>> {
    use aura_core::layout::ScalarLayout;
    static KINDS: OnceLock<(usize, Vec<JsonVariantKind>)> = OnceLock::new();
    let layout = crate::native_runtime::json_value_layout()?;
    if !std::ptr::eq(typed.layout(), layout) {
        return None;
    }
    let (address, kinds) = KINDS.get_or_init(|| {
        let kinds = (0..)
            .map_while(|index| layout.variant_name(index))
            .map(|name| match name.as_str() {
                "Null" => JsonVariantKind::Null,
                "Bool" => JsonVariantKind::Bool,
                "Int" => JsonVariantKind::Int,
                "Float" => JsonVariantKind::Float,
                "String" => JsonVariantKind::String,
                "Array" => JsonVariantKind::Array,
                "Object" => JsonVariantKind::Object,
                _ => JsonVariantKind::Other,
            })
            .collect();
        (std::ptr::from_ref(layout) as usize, kinds)
    });
    if *address != std::ptr::from_ref(layout) as usize {
        return None;
    }
    let kind = *kinds.get(typed.variant())?;
    Some(match kind {
        JsonVariantKind::Null if typed.is_empty() => Some(RuntimeJsonNode::Null),
        JsonVariantKind::Bool => match typed.scalar_bits(0) {
            Some((ScalarLayout::Bool, bits)) => Some(RuntimeJsonNode::Bool(bits != 0)),
            _ => return None,
        },
        JsonVariantKind::Int => match typed.scalar_bits(0) {
            Some((ScalarLayout::Int64, bits)) => Some(RuntimeJsonNode::Int(bits)),
            _ => return None,
        },
        JsonVariantKind::Float => match typed.scalar_bits(0) {
            Some((ScalarLayout::Float64, bits)) => {
                let value = f64::from_bits(bits as u64);
                value.is_finite().then_some(RuntimeJsonNode::Float(value))
            }
            _ => return None,
        },
        JsonVariantKind::String | JsonVariantKind::Array | JsonVariantKind::Object => {
            let Some(Cow::Borrowed(payload)) = typed.get(0) else {
                return None;
            };
            match (kind, payload) {
                (JsonVariantKind::String, Value::String(text)) => {
                    Some(RuntimeJsonNode::String(text))
                }
                (JsonVariantKind::Array, Value::Vec(values))
                    if json_array_metadata_is_exact(values) =>
                {
                    Some(RuntimeJsonNode::Array(&values.elements))
                }
                (JsonVariantKind::Object, Value::Map(entries))
                    if json_object_metadata_is_exact(entries) =>
                {
                    Some(RuntimeJsonNode::Object(&entries.entries))
                }
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// Writes `value` as [`json_codec::dumps`] writes the tree
/// [`runtime_value_to_json`] makes of it, without making the tree. Returns
/// `None` when either would fail, or a test hook watches them, so the
/// caller takes that path and reports what it reports.
fn json_dumps_runtime_direct(value: &Value, indent: Option<i64>) -> Option<String> {
    use json_codec::{
        write_container_suffix, write_float, write_int, write_item_prefix, write_string,
        BoundedOutput,
    };

    enum Frame<'a> {
        Array {
            values: &'a ListElements,
            next_index: usize,
            depth: usize,
        },
        Object {
            sorted: Vec<(&'a str, &'a Value)>,
            next_index: usize,
            depth: usize,
        },
    }

    #[cfg(any(test, feature = "test-support"))]
    if json_runtime_conversion_hooked()
        || JSON_RUNTIME_CONVERSION_ALLOCATION_BUDGET
            .with(Cell::get)
            .is_some()
    {
        return None;
    }
    let indent = match indent {
        Some(indent) if (0..=json_codec::MAX_JSON_INDENT).contains(&indent) => {
            Some(indent as usize)
        }
        Some(_) => return None,
        None => None,
    };
    let separator = if indent.is_some() { ": " } else { ":" };
    let mut remaining = json_runtime_node_limit();
    let mut output = BoundedOutput::with_room();
    let mut frames: Vec<Frame<'_>> = Vec::new();
    let mut spare: Vec<Vec<(&str, &Value)>> = Vec::new();
    let mut next = Some((value, 0usize));

    loop {
        if let Some((value, depth)) = next.take() {
            remaining = remaining.checked_sub(1)?;
            match runtime_json_node(value)? {
                RuntimeJsonNode::Null => output.push_str("null").ok()?,
                RuntimeJsonNode::Bool(value) => {
                    output.push_str(if value { "true" } else { "false" }).ok()?
                }
                RuntimeJsonNode::Int(value) => write_int(&mut output, value).ok()?,
                RuntimeJsonNode::Float(value) => write_float(&mut output, value).ok()?,
                RuntimeJsonNode::String(value) => write_string(&mut output, value).ok()?,
                RuntimeJsonNode::Tape(node) => {
                    // The node counts itself.
                    remaining += 1;
                    node.write(&mut output, indent, depth, &mut remaining)?;
                }
                RuntimeJsonNode::Array(values) => {
                    let child_depth = depth + 1;
                    if child_depth > json_codec::MAX_JSON_DEPTH {
                        return None;
                    }
                    output.push_str("[").ok()?;
                    if values.is_empty() {
                        output.push_str("]").ok()?;
                    } else {
                        // A `json.Value` list keeps its elements as values.
                        let first = values.value_at(0)?;
                        write_item_prefix(&mut output, indent, child_depth).ok()?;
                        frames.push(Frame::Array {
                            values,
                            next_index: 1,
                            depth,
                        });
                        next = Some((first, child_depth));
                    }
                }
                RuntimeJsonNode::Object(entries) => {
                    let child_depth = depth + 1;
                    if child_depth > json_codec::MAX_JSON_DEPTH {
                        return None;
                    }
                    let mut sorted = spare.pop().unwrap_or_default();
                    for (key, value) in entries.iter() {
                        let Value::String(key) = key else {
                            return None;
                        };
                        sorted.push((key, value));
                    }
                    sorted.sort_unstable_by(|left, right| left.0.cmp(right.0));
                    output.push_str("{").ok()?;
                    if let Some(&(key, first)) = sorted.first() {
                        write_item_prefix(&mut output, indent, child_depth).ok()?;
                        write_string(&mut output, key).ok()?;
                        output.push_str(separator).ok()?;
                        frames.push(Frame::Object {
                            sorted,
                            next_index: 1,
                            depth,
                        });
                        next = Some((first, child_depth));
                    } else {
                        spare.push(sorted);
                        output.push_str("}").ok()?;
                    }
                }
            }
        } else {
            match frames.pop()? {
                Frame::Array {
                    values,
                    next_index,
                    depth,
                } => {
                    if next_index == values.len() {
                        write_container_suffix(&mut output, indent, depth, true).ok()?;
                        output.push_str("]").ok()?;
                    } else {
                        let value = values.value_at(next_index)?;
                        output.push_str(",").ok()?;
                        write_item_prefix(&mut output, indent, depth + 1).ok()?;
                        frames.push(Frame::Array {
                            values,
                            next_index: next_index + 1,
                            depth,
                        });
                        next = Some((value, depth + 1));
                    }
                }
                Frame::Object {
                    mut sorted,
                    next_index,
                    depth,
                } => {
                    if let Some(&(key, value)) = sorted.get(next_index) {
                        output.push_str(",").ok()?;
                        write_item_prefix(&mut output, indent, depth + 1).ok()?;
                        write_string(&mut output, key).ok()?;
                        output.push_str(separator).ok()?;
                        frames.push(Frame::Object {
                            sorted,
                            next_index: next_index + 1,
                            depth,
                        });
                        next = Some((value, depth + 1));
                    } else {
                        write_container_suffix(&mut output, indent, depth, true).ok()?;
                        output.push_str("}").ok()?;
                        sorted.clear();
                        spare.push(sorted);
                    }
                }
            }
        }

        if next.is_none() && frames.is_empty() {
            return Some(output.text);
        }
    }
}

pub fn runtime_value_to_json(value: &Value) -> Result<JsonValue> {
    enum ConversionFrame<'a> {
        Array {
            values: &'a ListElements,
            next_index: usize,
            converted: Vec<JsonValue>,
            child_depth: usize,
        },
        Object {
            remaining: crate::collection_index::Iter<'a, (Value, Value)>,
            converted: Vec<(String, JsonValue)>,
            pending_key: &'a str,
            child_depth: usize,
        },
    }

    fn malformed(message: impl Into<String>) -> Diagnostic {
        Diagnostic::coded(
            "AU4001",
            format!("malformed runtime `json.Value`: {}", message.into()),
        )
    }

    fn clone_string(value: &str) -> Result<String> {
        let mut cloned = String::new();
        if !value.is_empty() {
            json_runtime_conversion_allocation_checkpoint()?;
            cloned
                .try_reserve(value.len())
                .map_err(json_runtime_allocation_error)?;
        }
        cloned.push_str(value);
        Ok(cloned)
    }

    let limit = json_runtime_node_limit();
    let mut remaining = limit;
    let mut frames = Vec::new();
    let mut next = Some((value, 0usize));
    let mut completed = None;

    loop {
        if let Some((value, depth)) = next.take() {
            consume_json_runtime_node(&mut remaining, limit)?;

            let Value::EnumVariant(variant) = value else {
                return Err(malformed(format!(
                    "expected `json.Value`, found `{}`",
                    value.render()
                )));
            };
            if nominal_runtime_base_name(&variant.enum_name) != "json.Value" {
                return Err(malformed(format!(
                    "expected enum `json.Value`, found `{}`",
                    nominal_runtime_base_name(&variant.enum_name)
                )));
            }

            // A variant in `json.Value`'s layout keeps a scalar payload in
            // its block, which has no `Value` to borrow, so it is read out
            // first; its other payloads are borrowed from their boxes.
            'node: {
                let read_out;
                let payloads: &[Value] = match &variant.payloads {
                    VariantPayloads::Json(node) => {
                        // The node was counted above, and counts itself.
                        remaining += 1;
                        completed = Some(node.to_json_value(
                            depth,
                            &mut || consume_json_runtime_node(&mut remaining, limit),
                            &mut |depth| json_runtime_child_depth(depth),
                        )?);
                        break 'node;
                    }
                    VariantPayloads::Values(payloads) => payloads,
                    VariantPayloads::Typed(_) => match variant.payloads.borrowed(0) {
                        Some(payload) if variant.payloads.len() == 1 => {
                            std::slice::from_ref(payload)
                        }
                        _ => {
                            read_out = variant
                                .payloads
                                .iter()
                                .map(Cow::into_owned)
                                .collect::<Vec<_>>();
                            completed =
                                json_runtime_leaf(variant.variant_name.as_str(), &read_out)?;
                            break 'node;
                        }
                    },
                };
                completed = match (variant.variant_name.as_str(), payloads) {
                    ("Null", []) => Some(JsonValue::Null),
                    ("Bool", [Value::Bool(value)]) => Some(JsonValue::Bool(*value)),
                    ("Int", [Value::Int(value)]) if json_int_metadata_is_exact(value) => {
                        let value = value
                            .as_i128()
                            .and_then(|value| i64::try_from(value).ok())
                            .ok_or_else(|| malformed("Value.Int payload is outside `int64`"))?;
                        Some(JsonValue::Int(value))
                    }
                    ("Int", [Value::Int(_)]) => {
                        return Err(malformed(
                            "Value.Int payload must be exactly `int64` at runtime",
                        ))
                    }
                    ("Float", [Value::Float(value)]) => Some(JsonValue::Float(*value)),
                    ("String", [Value::String(value)]) => {
                        Some(JsonValue::String(clone_string(value)?))
                    }
                    ("Array", [Value::Vec(values)]) if json_array_metadata_is_exact(values) => {
                        let child_depth = json_runtime_child_depth(depth)?;
                        let capacity = json_runtime_container_capacity(
                            values.elements.len(),
                            remaining,
                            limit,
                        )?;
                        let mut converted = Vec::new();
                        json_runtime_conversion_try_reserve(&mut converted, capacity)?;
                        if values.elements.is_empty() {
                            Some(JsonValue::Array(converted))
                        } else {
                            frames
                                .try_reserve(1)
                                .map_err(json_runtime_allocation_error)?;
                            // `json.Value` elements are variants, never scalars.
                            let elements = &values.elements;
                            frames.push(ConversionFrame::Array {
                                values: elements,
                                next_index: 1,
                                converted,
                                child_depth,
                            });
                            next = elements.value_at(0).map(|element| (element, child_depth));
                            None
                        }
                    }
                    ("Array", [Value::Vec(_)]) => {
                        return Err(malformed(
                            "Value.Array payload must be exactly `list[json.Value]` at runtime",
                        ))
                    }
                    ("Object", [Value::Map(entries)]) if json_object_metadata_is_exact(entries) => {
                        let child_depth = json_runtime_child_depth(depth)?;
                        let capacity = json_runtime_container_capacity(
                            entries.entries.len(),
                            remaining,
                            limit,
                        )?;
                        let mut converted = Vec::new();
                        json_runtime_conversion_try_reserve(&mut converted, capacity)?;
                        let mut remaining = entries.entries.iter();
                        if let Some((key, value)) = remaining.next() {
                            let Value::String(key) = key else {
                                return Err(malformed(format!(
                                    "Value.Object key must be `str`, found `{}`",
                                    key.render()
                                )));
                            };
                            frames
                                .try_reserve(1)
                                .map_err(json_runtime_allocation_error)?;
                            frames.push(ConversionFrame::Object {
                                remaining,
                                converted,
                                pending_key: key,
                                child_depth,
                            });
                            next = Some((value, child_depth));
                            None
                        } else {
                            Some(JsonValue::Object(converted))
                        }
                    }
                    ("Object", [Value::Map(_)]) => return Err(malformed(
                        "Value.Object payload must be exactly `dict[str, json.Value]` at runtime",
                    )),
                    (variant_name, _) => {
                        return Err(malformed(format!(
                            "variant `{variant_name}` has an invalid payload shape"
                        )))
                    }
                };
            }
        } else {
            let frame = frames
                .pop()
                .expect("runtime JSON conversion always has a pending frame");
            match frame {
                ConversionFrame::Array {
                    values,
                    mut next_index,
                    mut converted,
                    child_depth,
                } => {
                    converted.push(
                        completed
                            .take()
                            .expect("a completed JSON array child has a value"),
                    );
                    if let Some(value) = values.value_at(next_index) {
                        next_index += 1;
                        frames
                            .try_reserve(1)
                            .map_err(json_runtime_allocation_error)?;
                        frames.push(ConversionFrame::Array {
                            values,
                            next_index,
                            converted,
                            child_depth,
                        });
                        next = Some((value, child_depth));
                    } else {
                        completed = Some(JsonValue::Array(converted));
                    }
                }
                ConversionFrame::Object {
                    mut remaining,
                    mut converted,
                    pending_key,
                    child_depth,
                } => {
                    let value = completed
                        .take()
                        .expect("a completed JSON object child has a value");
                    converted.push((clone_string(pending_key)?, value));
                    if let Some((key, value)) = remaining.next() {
                        let Value::String(key) = key else {
                            return Err(malformed(format!(
                                "Value.Object key must be `str`, found `{}`",
                                key.render()
                            )));
                        };
                        frames
                            .try_reserve(1)
                            .map_err(json_runtime_allocation_error)?;
                        frames.push(ConversionFrame::Object {
                            remaining,
                            converted,
                            pending_key: key,
                            child_depth,
                        });
                        next = Some((value, child_depth));
                    } else {
                        completed = Some(JsonValue::Object(converted));
                    }
                }
            }
        }

        if next.is_none() && frames.is_empty() {
            return Ok(completed.expect("completed runtime JSON conversion has a value"));
        }
    }
}

/// The `json.Value` of a variant with no payload or a scalar one, read out
/// of the variant's layout.
fn json_runtime_leaf(variant_name: &str, payloads: &[Value]) -> Result<Option<JsonValue>> {
    let malformed = |message: &str| {
        Diagnostic::coded(
            "AU4001",
            format!("malformed runtime `json.Value` for json.dumps: {message}"),
        )
    };
    match (variant_name, payloads) {
        ("Null", []) => Ok(Some(JsonValue::Null)),
        ("Bool", [Value::Bool(value)]) => Ok(Some(JsonValue::Bool(*value))),
        ("Int", [Value::Int(value)]) if json_int_metadata_is_exact(value) => value
            .as_i128()
            .and_then(|value| i64::try_from(value).ok())
            .map(|value| Some(JsonValue::Int(value)))
            .ok_or_else(|| malformed("Value.Int payload is outside `int64`")),
        ("Float", [Value::Float(value)]) => Ok(Some(JsonValue::Float(*value))),
        (variant_name, _) => Err(malformed(&format!(
            "variant `{variant_name}` has an invalid payload shape"
        ))),
    }
}

pub fn json_int_metadata_is_exact(value: &IntegerValue) -> bool {
    value.runtime_kind() == Some(IntegerKind::Int64)
}

fn json_exact_nominal_type(value: &Type, expected_name: &str) -> bool {
    matches!(
        value,
        Type::Named(name, arguments) if name == expected_name && arguments.is_empty()
    )
}

pub fn json_array_metadata_is_exact(value: &VecValue) -> bool {
    json_exact_nominal_type(&value.element_type, "json.Value")
}

pub fn json_object_metadata_is_exact(value: &MapValue) -> bool {
    json_exact_nominal_type(&value.key_type, "str")
        && json_exact_nominal_type(&value.value_type, "json.Value")
}

fn json_runtime_child_depth(depth: usize) -> Result<usize> {
    let child_depth = depth.saturating_add(1);
    if child_depth <= json_codec::MAX_JSON_DEPTH {
        Ok(child_depth)
    } else {
        Err(json_dump_error_to_diagnostic(
            JsonCodecError::NestingTooDeep {
                limit: json_codec::MAX_JSON_DEPTH,
                line: 0,
                column: 0,
                offset: 0,
            },
        ))
    }
}

fn json_runtime_allocation_error(error: std::collections::TryReserveError) -> Diagnostic {
    Diagnostic::coded(
        "AU4005",
        format!("memory allocation failed while preparing JSON output: {error}"),
    )
}

fn json_runtime_conversion_try_reserve<T>(values: &mut Vec<T>, additional: usize) -> Result<()> {
    if additional == 0 {
        return Ok(());
    }
    json_runtime_conversion_allocation_checkpoint()?;
    values
        .try_reserve(additional)
        .map_err(json_runtime_allocation_error)
}

fn json_error_variant(variant_name: &'static str, payloads: Vec<Value>) -> Result<Value> {
    json_runtime_enum_value("json.Error", variant_name, payloads)
}

fn json_location_payload(line: usize, column: usize) -> Result<Vec<Value>> {
    let mut payloads = Vec::new();
    json_parse_try_reserve(&mut payloads, 2)?;
    payloads.push(Value::Int(IntegerValue::from_i32(
        i32::try_from(line).expect("JSON input limit keeps error lines inside `int32`"),
    )));
    payloads.push(Value::Int(IntegerValue::from_i32(
        i32::try_from(column).expect("JSON input limit keeps error columns inside `int32`"),
    )));
    Ok(payloads)
}

fn json_parse_error_value(error: JsonCodecError) -> Result<Value> {
    match error {
        JsonCodecError::Syntax {
            message,
            line,
            column,
            ..
        } => {
            let mut payloads = Vec::new();
            json_parse_try_reserve(&mut payloads, 3)?;
            payloads.push(Value::String(message.into()));
            payloads.extend(json_location_payload(line, column)?);
            json_error_variant("Syntax", payloads)
        }
        JsonCodecError::NumberOutOfRange { line, column, .. } => {
            json_error_variant("NumberOutOfRange", json_location_payload(line, column)?)
        }
        JsonCodecError::NestingTooDeep {
            limit,
            line,
            column,
            ..
        } => {
            let mut payloads = Vec::new();
            json_parse_try_reserve(&mut payloads, 3)?;
            payloads.push(Value::Int(IntegerValue::from_i32(
                i32::try_from(limit).expect("JSON depth limit fits `int32`"),
            )));
            payloads.extend(json_location_payload(line, column)?);
            json_error_variant("NestingTooDeep", payloads)
        }
        JsonCodecError::InputTooLarge {
            actual_bytes,
            limit_bytes,
        } => {
            let mut payloads = Vec::new();
            json_parse_try_reserve(&mut payloads, 2)?;
            payloads.push(Value::Int(IntegerValue::from_i64(
                i64::try_from(actual_bytes)
                    .expect("JSON input size is bounded by Aura String capacity"),
            )));
            payloads.push(Value::Int(IntegerValue::from_i64(
                i64::try_from(limit_bytes).expect("JSON input limit fits `int64`"),
            )));
            json_error_variant("InputTooLarge", payloads)
        }
        JsonCodecError::InvalidIndent { .. }
        | JsonCodecError::NonFiniteNumber
        | JsonCodecError::OutputTooLarge { .. }
        | JsonCodecError::MaterializationTooLarge { .. }
        | JsonCodecError::AllocationFailed => {
            unreachable!("JSON parse resource failures are diagnostics, not json.Error values")
        }
    }
}

pub fn json_dump_error_to_diagnostic(error: JsonCodecError) -> Diagnostic {
    let code = match error {
        JsonCodecError::InvalidIndent { .. } | JsonCodecError::NestingTooDeep { .. } => "AU4003",
        JsonCodecError::NonFiniteNumber => "AU4001",
        JsonCodecError::OutputTooLarge { .. }
        | JsonCodecError::MaterializationTooLarge { .. }
        | JsonCodecError::AllocationFailed => "AU4005",
        JsonCodecError::Syntax { .. }
        | JsonCodecError::NumberOutOfRange { .. }
        | JsonCodecError::InputTooLarge { .. } => {
            unreachable!("json.dumps only returns serialization errors")
        }
    };
    Diagnostic::coded(code, error.to_string())
}

fn host_json_variant<'a>(value: &'a Value, call: &str) -> Result<&'a EnumVariantValue> {
    match value {
        Value::EnumVariant(variant)
            if nominal_runtime_base_name(&variant.enum_name) == "json.Value" =>
        {
            Ok(variant)
        }
        other => Err(Diagnostic::coded(
            "AU4001",
            format!(
                "`{call}` expected a runtime `json.Value`, found `{}`",
                other.render()
            ),
        )),
    }
}

fn host_json_exact_payload(
    value: &Value,
    expected_variant: &str,
    call: &str,
) -> Result<Option<Value>> {
    let variant = host_json_variant(value, call)?;
    if variant.variant_name != expected_variant {
        return Ok(None);
    }
    match variant.payloads.get(0) {
        Some(payload) if variant.payloads.len() == 1 => Ok(Some(payload.into_owned())),
        _ => Err(Diagnostic::coded(
            "AU4001",
            format!("malformed runtime `json.Value.{expected_variant}` payload in `{call}`"),
        )),
    }
}

fn host_json_into_exact_payload(
    value: Value,
    expected_variant: &str,
    call: &str,
) -> Result<Option<Value>> {
    let Value::EnumVariant(mut variant) = value else {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("`{call}` expected a runtime `json.Value`"),
        ));
    };
    if nominal_runtime_base_name(&variant.enum_name) != "json.Value" {
        return Err(Diagnostic::coded(
            "AU4001",
            format!(
                "`{call}` expected enum `json.Value`, found `{}`",
                nominal_runtime_base_name(&variant.enum_name)
            ),
        ));
    }
    if variant.variant_name != expected_variant {
        return Ok(None);
    }
    if variant.payloads.len() != 1 {
        return Err(Diagnostic::coded(
            "AU4001",
            format!("malformed runtime `json.Value.{expected_variant}` payload in `{call}`"),
        ));
    }
    Ok(variant.payloads.values_mut().pop())
}

fn host_json_indent_arg(value: &Value) -> Result<Option<i64>> {
    let payload = match value {
        Value::Unit => return Ok(None),
        Value::Union(union) => match &*union.payload {
            Value::Unit => return Ok(None),
            payload => payload,
        },
        other => other,
    };
    match payload {
        Value::Int(value) => {
            if !json_int_metadata_is_exact(value) {
                return Err(Diagnostic::coded(
                    "AU4001",
                    "`json::dumps` expects `indent` to contain an `int64`",
                ));
            }
            let indent = value
                .as_i128()
                .and_then(|value| i64::try_from(value).ok())
                .expect("exact int64 metadata guarantees an int64 runtime value");
            Ok(Some(indent))
        }
        _ => Err(Diagnostic::coded(
            "AU4001",
            "`json::dumps` expects `indent` to be `int64 | None`",
        )),
    }
}

fn legacy_json_value_is_finite(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Number(number) => {
            number.as_i64().is_some()
                || number.as_u64().is_some()
                || number.as_f64().is_some_and(f64::is_finite)
        }
        serde_json::Value::Array(values) => values.iter().all(legacy_json_value_is_finite),
        serde_json::Value::Object(entries) => entries.values().all(legacy_json_value_is_finite),
        _ => true,
    }
}

fn legacy_json_is_valid(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .is_ok_and(|value| legacy_json_value_is_finite(&value))
}

fn evaluate_host_builtin_with_args(
    name: &str,
    args: Vec<Value>,
    program_args: Option<&[String]>,
) -> Result<Value> {
    if bytes_host_builtin_name(name) {
        host_expect_arity(name, &args, 1)?;
        return evaluate_bytes_host_builtin_ref(name, &args[0])
            .expect("recognized byte host builtin should be dispatched");
    }

    match host_builtins::host_builtin_function(name) {
        Some(function) => function(args, program_args),
        None => Err(Diagnostic::new(format!("unknown host builtin `{name}`"))),
    }
}

pub fn evaluate_host_builtin(name: &str, args: Vec<Value>) -> Result<Value> {
    evaluate_host_builtin_with_args(name, args, None)
}

pub fn evaluate_host_builtin_with_program_args(
    name: &str,
    args: Vec<Value>,
    program_args: &[String],
) -> Result<Value> {
    evaluate_host_builtin_with_args(name, args, Some(program_args))
}

/// Evaluates a host builtin that may access raw memory (`mem::*`).
///
/// # Safety
///
/// Any raw-memory address passed to a `mem::*` builtin must satisfy the
/// operation's validity contract.
pub unsafe fn evaluate_unsafe_host_builtin_with_program_args(
    name: &str,
    args: Vec<Value>,
    program_args: &[String],
) -> Result<Value> {
    if let Some(function) = host_builtins::unsafe_mem_builtin_function(name) {
        return unsafe { function(args, Some(program_args)) };
    }
    evaluate_host_builtin_with_args(name, args, Some(program_args))
}

pub fn send_error_closed(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SendError"),
        variant_name: RuntimeName::from_static("Closed"),
        payloads: vec![value].into(),
    })
}

pub fn send_error_cancelled(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SendError"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: vec![value].into(),
    })
}

pub fn send_error_timed_out(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SendError"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: vec![value].into(),
    })
}

pub fn send_error_full(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SendError"),
        variant_name: RuntimeName::from_static("Full"),
        payloads: vec![value].into(),
    })
}

pub fn queue_receive_item(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("QueueReceive"),
        variant_name: RuntimeName::from_static("Item"),
        payloads: vec![value].into(),
    })
}

pub fn queue_receive_closed() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("QueueReceive"),
        variant_name: RuntimeName::from_static("Closed"),
        payloads: Vec::new().into(),
    })
}

pub fn queue_receive_timed_out() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("QueueReceive"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: Vec::new().into(),
    })
}

pub fn queue_receive_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("QueueReceive"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn task_result_ready(value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("TaskResult"),
        variant_name: RuntimeName::from_static("Ready"),
        payloads: vec![value].into(),
    })
}

pub fn task_result_error(message: String) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("TaskResult"),
        variant_name: RuntimeName::from_static("Error"),
        payloads: vec![Value::String(message.into())].into(),
    })
}

pub fn task_result_timed_out() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("TaskResult"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: Vec::new().into(),
    })
}

pub fn task_result_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("TaskResult"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn select_outcome_queue(index: i64, outcome: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SelectOutcome"),
        variant_name: RuntimeName::from_static("Queue"),
        payloads: vec![Value::Int(IntegerValue::from_i64(index)), outcome].into(),
    })
}

pub fn select_outcome_task(index: i64, outcome: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SelectOutcome"),
        variant_name: RuntimeName::from_static("Task"),
        payloads: vec![Value::Int(IntegerValue::from_i64(index)), outcome].into(),
    })
}

pub fn select_outcome_deadline(index: i64) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SelectOutcome"),
        variant_name: RuntimeName::from_static("Deadline"),
        payloads: vec![Value::Int(IntegerValue::from_i64(index))].into(),
    })
}

pub fn select_outcome_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SelectOutcome"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn wait_any_ready(index: i64, value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAny"),
        variant_name: RuntimeName::from_static("Ready"),
        payloads: vec![Value::Int(IntegerValue::from_i64(index)), value].into(),
    })
}

pub fn wait_any_error(index: i64, message: String) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAny"),
        variant_name: RuntimeName::from_static("Error"),
        payloads: vec![
            Value::Int(IntegerValue::from_i64(index)),
            Value::String(message.into()),
        ]
        .into(),
    })
}

pub fn wait_any_timed_out() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAny"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: Vec::new().into(),
    })
}

pub fn wait_any_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAny"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn wait_all_ready(values: Vec<Value>) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAll"),
        variant_name: RuntimeName::from_static("Ready"),
        payloads: (vec![Value::Vec(VecValue {
            element_type: SharedType::named("Unknown"),
            elements: values.into(),
            str_view: Default::default(),
        })])
        .into(),
    })
}

pub fn wait_all_error(index: i64, message: String) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAll"),
        variant_name: RuntimeName::from_static("Error"),
        payloads: vec![
            Value::Int(IntegerValue::from_i64(index)),
            Value::String(message.into()),
        ]
        .into(),
    })
}

pub fn wait_all_timed_out() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAll"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: Vec::new().into(),
    })
}

pub fn wait_all_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("WaitAll"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn process_stdio_inherit() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Stdio"),
        variant_name: RuntimeName::from_static("Inherit"),
        payloads: Vec::new().into(),
    })
}

pub fn process_stdio_null() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Stdio"),
        variant_name: RuntimeName::from_static("Null"),
        payloads: Vec::new().into(),
    })
}

pub fn process_stdio_pipe() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Stdio"),
        variant_name: RuntimeName::from_static("Pipe"),
        payloads: Vec::new().into(),
    })
}

pub fn process_exit_status(status: StdExitStatus) -> Value {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return Value::EnumVariant(EnumVariantValue {
                enum_name: RuntimeName::from_static("ExitStatus"),
                variant_name: RuntimeName::from_static("Signaled"),
                payloads: (vec![Value::Int(IntegerValue::from_signed(signal as i128))]).into(),
            });
        }
    }
    let code = status.code().unwrap_or_default();
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("ExitStatus"),
        variant_name: RuntimeName::from_static("Exited"),
        payloads: (vec![Value::Int(IntegerValue::from_signed(code as i128))]).into(),
    })
}

pub fn process_wait_exited(status: StdExitStatus) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Wait"),
        variant_name: RuntimeName::from_static("Exited"),
        payloads: vec![process_exit_status(status)].into(),
    })
}

pub fn process_wait_timed_out() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Wait"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: Vec::new().into(),
    })
}

pub fn process_wait_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Wait"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn process_wait_failed(error: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("Wait"),
        variant_name: RuntimeName::from_static("Failed"),
        payloads: vec![error].into(),
    })
}

pub fn process_supervisor_wait_event(event: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SupervisorWait"),
        variant_name: RuntimeName::from_static("Event"),
        payloads: vec![event].into(),
    })
}

pub fn process_supervisor_wait_timed_out() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SupervisorWait"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: Vec::new().into(),
    })
}

pub fn process_supervisor_wait_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SupervisorWait"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn process_supervisor_event_exited(
    name: String,
    status: StdExitStatus,
    restart_count: IntegerValue,
) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SupervisorEvent"),
        variant_name: RuntimeName::from_static("Exited"),
        payloads: vec![
            Value::String(name.into()),
            process_exit_status(status),
            Value::Int(restart_count),
        ]
        .into(),
    })
}

pub fn process_supervisor_event_restarted(
    name: String,
    status: StdExitStatus,
    restart_count: IntegerValue,
) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SupervisorEvent"),
        variant_name: RuntimeName::from_static("Restarted"),
        payloads: vec![
            Value::String(name.into()),
            process_exit_status(status),
            Value::Int(restart_count),
        ]
        .into(),
    })
}

pub fn process_supervisor_event_failed(
    name: String,
    error: Value,
    restart_count: IntegerValue,
) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("SupervisorEvent"),
        variant_name: RuntimeName::from_static("Failed"),
        payloads: vec![Value::String(name.into()), error, Value::Int(restart_count)].into(),
    })
}

pub fn process_error_no_command() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("process.Error"),
        variant_name: RuntimeName::from_static("NoCommand"),
        payloads: Vec::new().into(),
    })
}

pub fn process_error_timed_out() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("process.Error"),
        variant_name: RuntimeName::from_static("TimedOut"),
        payloads: Vec::new().into(),
    })
}

pub fn process_error_cancelled() -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("process.Error"),
        variant_name: RuntimeName::from_static("Cancelled"),
        payloads: Vec::new().into(),
    })
}

pub fn process_error_io(error: io::Error) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("process.Error"),
        variant_name: RuntimeName::from_static("Io"),
        payloads: vec![io_error(error)].into(),
    })
}

pub fn process_error_spawn(message: String) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("process.Error"),
        variant_name: RuntimeName::from_static("Spawn"),
        payloads: vec![Value::String(message.into())].into(),
    })
}

pub fn process_error_other(message: String) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("process.Error"),
        variant_name: RuntimeName::from_static("Other"),
        payloads: vec![Value::String(message.into())].into(),
    })
}

pub fn decode_process_stdio(value: &Value, label: &str) -> Result<ProcessStdioConfig> {
    match value {
        Value::EnumVariant(variant)
            if matches!(variant.enum_name.as_str(), "Stdio" | "process.Stdio") =>
        {
            match variant.variant_name.as_str() {
                "Inherit" => Ok(ProcessStdioConfig::Inherit),
                "Null" => Ok(ProcessStdioConfig::Null),
                "Pipe" => Ok(ProcessStdioConfig::Pipe),
                _ => Err(Diagnostic::new(format!(
                    "`{}` received an unknown `process.Stdio` variant `{}`",
                    label, variant.variant_name
                ))),
            }
        }
        other => Err(Diagnostic::new(format!(
            "`{}` expects `process.Stdio`, found `{}`",
            label,
            other.render()
        ))),
    }
}

pub fn decode_process_restart_policy(value: &Value, label: &str) -> Result<ProcessRestartPolicy> {
    match value {
        Value::EnumVariant(variant)
            if matches!(
                variant.enum_name.as_str(),
                "RestartPolicy" | "process.RestartPolicy"
            ) =>
        {
            match variant.variant_name.as_str() {
                "Never" => Ok(ProcessRestartPolicy::Never),
                "OnFailure" => Ok(ProcessRestartPolicy::OnFailure),
                "Always" => Ok(ProcessRestartPolicy::Always),
                _ => Err(Diagnostic::new(format!(
                    "`{}` received an unknown `process.RestartPolicy` variant `{}`",
                    label, variant.variant_name
                ))),
            }
        }
        other => Err(Diagnostic::new(format!(
            "`{}` expects `process.RestartPolicy`, found `{}`",
            label,
            other.render()
        ))),
    }
}

pub fn io_error(error: io::Error) -> Value {
    let (variant_name, payloads) = match error.kind() {
        io::ErrorKind::NotFound => ("NotFound", Vec::new()),
        io::ErrorKind::PermissionDenied => ("PermissionDenied", Vec::new()),
        io::ErrorKind::AlreadyExists => ("AlreadyExists", Vec::new()),
        io::ErrorKind::IsADirectory => ("IsDirectory", Vec::new()),
        io::ErrorKind::ConnectionRefused => ("ConnectionRefused", Vec::new()),
        io::ErrorKind::ConnectionReset => ("ConnectionReset", Vec::new()),
        io::ErrorKind::ConnectionAborted => ("ConnectionAborted", Vec::new()),
        io::ErrorKind::NotConnected => ("NotConnected", Vec::new()),
        io::ErrorKind::AddrInUse => ("AddrInUse", Vec::new()),
        io::ErrorKind::AddrNotAvailable => ("AddrNotAvailable", Vec::new()),
        io::ErrorKind::BrokenPipe if error.to_string() == "resource is closed" => {
            ("Closed", Vec::new())
        }
        io::ErrorKind::Interrupted if error.to_string() == "operation cancelled" => {
            ("Cancelled", Vec::new())
        }
        io::ErrorKind::BrokenPipe => ("BrokenPipe", Vec::new()),
        io::ErrorKind::TimedOut => ("TimedOut", Vec::new()),
        io::ErrorKind::WouldBlock => ("WouldBlock", Vec::new()),
        io::ErrorKind::UnexpectedEof => ("UnexpectedEof", Vec::new()),
        io::ErrorKind::InvalidInput => ("InvalidInput", Vec::new()),
        io::ErrorKind::InvalidData => ("InvalidData", Vec::new()),
        _ => ("Other", vec![Value::String(error.to_string().into())]),
    };
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("io.Error"),
        variant_name: variant_name.to_string().into(),
        payloads: payloads.into(),
    })
}

#[cfg(test)]
#[path = "runtime_value_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "runtime_value_deep_tests.rs"]
mod deep_tests;

/// Unix reports a seek before the start of a file as `EINVAL`, which Rust
/// maps to `InvalidInput`. Windows reports `ERROR_NEGATIVE_SEEK` (131), which
/// Rust leaves as `Other`; give programs the same error on every platform.
fn normalize_negative_seek(error: io::Error) -> io::Error {
    #[cfg(windows)]
    if error.raw_os_error() == Some(131) {
        return io::Error::new(
            io::ErrorKind::InvalidInput,
            "file seek moves before the start of the file",
        );
    }
    error
}

#[cfg(test)]
#[path = "http_listener_tests.rs"]
mod http_listener_tests;
