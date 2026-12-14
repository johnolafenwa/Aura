//! Zstandard host calls. Reuse the archive module's status tuples and I/O
//! errors so that file and tar streams have the same boundary conventions.

use super::*;
use crate::runtime_value::host_builtins::host_bytes_arg;
use crate::zstd_codec::{encoder, Decoder};

type FileEncoder = zstd::Encoder<'static, BufWriter<File>>;
type Outcome<T> = std::result::Result<T, ArchiveError>;

fn level_arg(args: &[Value], name: &str) -> Result<i32> {
    let level = int_arg(args, 1, name)?;
    if !(1..=19).contains(&level) {
        return Err(domain_error(name, "requires a level from 1 to 19"));
    }
    Ok(level as i32)
}

fn limit_arg(args: &[Value], name: &str) -> Result<u64> {
    non_negative_limit(int_arg(args, 1, name)?, name, "max_bytes")
}

fn decode_error(error: io::Error, limit: u64) -> ArchiveError {
    if error.kind() == io::ErrorKind::FileTooLarge {
        ArchiveError::TooLarge(limit as i64)
    } else if matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData
    ) {
        invalid_archive_err(error)
    } else {
        error.into()
    }
}

pub(crate) fn compress(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::compress";
    expect_arity(name, &args, 2)?;
    let data = host_bytes_arg(&args, 0, name)?;
    let level = level_arg(&args, name)?;
    crate::builtin_limit::check(zstd::compress_bound(data.len()) as u64)?;
    let packed = zstd::bulk::compress(&data, level)
        .map_err(|error| Diagnostic::coded("AU4005", format!("zstd.compress failed: {error}")))?;
    if packed.len() > crate::bytes_codec::MAX_CODEC_OUTPUT_LEN {
        return Err(domain_error(
            name,
            "compressed data exceeds the list size limit",
        ));
    }
    Ok(bytes_val(packed))
}

pub(crate) fn decompress(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::__aura_decompress";
    expect_arity(name, &args, 2)?;
    let data = host_bytes_arg(&args, 0, name)?;
    let limit = limit_arg(&args, name)?;
    if limit > crate::bytes_codec::MAX_CODEC_OUTPUT_LEN as u64 {
        return Err(domain_error(name, "max_bytes exceeds the list size limit"));
    }
    let available =
        crate::builtin_limit::allowance().map_or(limit, |allowed| limit.min(allowed as u64));
    let mut bytes = Vec::new();
    let result = Decoder::new(data.as_ref(), available)
        .and_then(|mut stream| stream.read_to_end(&mut bytes))
        .map(|_| bytes)
        .map_err(|error| decode_error(error, available));
    if available < limit && matches!(result, Err(ArchiveError::TooLarge(_))) {
        return Err(crate::builtin_limit::exhausted());
    }
    Ok(status_bytes_tuple(result))
}

enum Stream {
    Reader(Decoder<File>, u64),
    Writer(Option<FileEncoder>),
}

type Streams = HashMap<i64, Arc<Mutex<Stream>>>;

fn streams() -> std::sync::MutexGuard<'static, Streams> {
    static STREAMS: OnceLock<Mutex<Streams>> = OnceLock::new();
    lock_mutex(STREAMS.get_or_init(|| Mutex::new(HashMap::new())))
}

fn register(stream: Stream) -> i64 {
    use std::sync::atomic::{AtomicI64, Ordering};
    static NEXT_ID: AtomicI64 = AtomicI64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    streams().insert(id, Arc::new(Mutex::new(stream)));
    id
}

pub(crate) fn open(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::__aura_open";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let limit = limit_arg(&args, name)?;
    let result = File::open(path)
        .and_then(|file| Decoder::new(file, limit))
        .map(|decoder| register(Stream::Reader(decoder, limit)));
    Ok(status_handle_tuple(result.map_err(Into::into)))
}

pub(crate) fn read_chunk(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::__aura_read_chunk";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let count = chunk_size_arg(int_arg(&args, 1, name)?, name)?;
    let stream = streams().get(&handle).cloned();
    let result = stream.ok_or(ArchiveError::Closed).and_then(|stream| {
        let mut guard = lock_mutex(&stream);
        let Stream::Reader(reader, limit) = &mut *guard else {
            return Err(ArchiveError::Closed);
        };
        let mut buf = vec![0; count.min(STREAM_CHUNK_BYTES)];
        let len = reader
            .read(&mut buf)
            .map_err(|err| decode_error(err, *limit))?;
        buf.truncate(len);
        Ok((len != 0).then_some(buf))
    });
    Ok(status_chunk_tuple(result))
}

fn create_encoder(path: &str, level: i32) -> io::Result<FileEncoder> {
    encoder(BufWriter::new(File::create(path)?), level)
}

pub(crate) fn create(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::__aura_create";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let level = level_arg(&args, name)?;
    let result = create_encoder(path, level).map(|writer| register(Stream::Writer(Some(writer))));
    Ok(status_handle_tuple(result.map_err(Into::into)))
}

pub(crate) fn write(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::__aura_write";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let data = host_bytes_arg(&args, 1, name)?;
    let stream = streams().get(&handle).cloned();
    let result =
        stream
            .ok_or(ArchiveError::Closed)
            .and_then(|stream| match &mut *lock_mutex(&stream) {
                Stream::Writer(Some(writer)) => writer.write_all(&data).map_err(Into::into),
                _ => Err(ArchiveError::Closed),
            });
    Ok(status_unit_tuple(result))
}

pub(crate) fn finish(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::__aura_finish";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    let stream = streams().remove(&handle);
    let result = stream.ok_or(ArchiveError::Closed).and_then(|stream| {
        let mut guard = lock_mutex(&stream);
        let Stream::Writer(writer) = &mut *guard else {
            return Err(ArchiveError::Closed);
        };
        writer
            .take()
            .ok_or(ArchiveError::Closed)?
            .finish()?
            .flush()?;
        Ok(())
    });
    Ok(status_unit_tuple(result))
}

pub(crate) fn close(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zstd::__aura_close";
    expect_arity(name, &args, 1)?;
    streams().remove(&int_arg(&args, 0, name)?);
    Ok(Value::Unit)
}

fn tar_reader(input: impl Read + Send + 'static, limit: u64) -> Outcome<i64> {
    let state = TarStreamState {
        reader: Box::new(Decoder::new(input, limit)?),
        validate_trailer: true,
        current_entry_id: None,
        remaining_payload: 0,
        remaining_padding: 0,
        global_pax: PaxOverrides::default(),
        eof: false,
    };
    let mut table = lock_table();
    let id = table.alloc_id();
    table.tar_readers.insert(id, Arc::new(Mutex::new(state)));
    Ok(id)
}

pub(crate) fn tar_open(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_open_zst";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let limit = limit_arg(&args, name)?;
    let result = File::open(path)
        .map_err(ArchiveError::from)
        .and_then(|input| tar_reader(input, limit));
    Ok(status_handle_tuple(result))
}

pub(crate) fn tar_open_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_open_zst_bytes";
    expect_arity(name, &args, 2)?;
    let data = bytes_arg(&args, 0, name)?;
    let limit = limit_arg(&args, name)?;
    Ok(status_handle_tuple(tar_reader(Cursor::new(data), limit)))
}

impl TarEncoder for FileEncoder {
    fn finish_file(self: Box<Self>) -> io::Result<()> {
        (*self).finish()?.flush()
    }
}

pub(crate) fn tar_create(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_create_zst";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let level = level_arg(&args, name)?;
    let result = create_encoder(path, level).map(|writer| {
        let sink = TarWriterSink::Compressed(TarBuilder::new(Box::new(writer)));
        let mut table = lock_table();
        let id = table.alloc_id();
        table.tar_writers.insert(
            id,
            Arc::new(Mutex::new(TarWriterState { sink: Some(sink) })),
        );
        id
    });
    Ok(status_handle_tuple(result.map_err(Into::into)))
}
