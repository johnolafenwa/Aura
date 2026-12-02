use super::*;
use crate::runtime_value::host_builtins;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn call(name: &str, args: Vec<Value>) -> Result<Value> {
    host_builtins::host_builtin_function(name).expect("a sqlite host builtin")(args, None)
}

fn str_val(s: &str) -> Value {
    Value::string(s.to_string())
}

fn expect_int(value: &Value) -> i64 {
    match value {
        Value::Int(v) => v.as_i128().expect("i128") as i64,
        other => panic!("expected int, got {other:?}"),
    }
}

fn expect_tuple(value: Value) -> Vec<Value> {
    match value {
        Value::Tuple(tuple) => tuple.elements,
        other => panic!("expected tuple, got {other:?}"),
    }
}

fn expect_ok_int(value: Value) -> i64 {
    let elems = expect_tuple(value);
    assert_eq!(
        expect_int(&elems[0]),
        STATUS_OK,
        "expected STATUS_OK, got {elems:?}"
    );
    expect_int(&elems[3])
}

fn expect_ok_unit(value: Value) {
    let elems = expect_tuple(value);
    assert_eq!(
        expect_int(&elems[0]),
        STATUS_OK,
        "expected STATUS_OK, got {elems:?}"
    );
}

fn expect_err_tuple(value: Value) -> (i64, i64, i64) {
    let elems = expect_tuple(value);
    let status = expect_int(&elems[0]);
    assert!(status > 0, "expected error status > 0, got {elems:?}");
    (status, expect_int(&elems[1]), expect_int(&elems[2]))
}

fn pack_positional(values: &[SqlValue]) -> Vec<Value> {
    let mut tags = Vec::new();
    let mut ints = Vec::new();
    let mut floats = Vec::new();
    let mut texts = Vec::new();
    let mut blobs = Vec::new();
    for v in values {
        match v {
            SqlValue::Null => tags.push(TAG_NULL),
            SqlValue::Int(n) => {
                tags.push(TAG_INT);
                ints.push(*n);
            }
            SqlValue::Float(f) => {
                tags.push(TAG_FLOAT);
                floats.push(*f);
            }
            SqlValue::Text(s) => {
                tags.push(TAG_TEXT);
                texts.push(s.clone());
            }
            SqlValue::Blob(b) => {
                tags.push(TAG_BLOB);
                blobs.push(b.clone());
            }
        }
    }
    vec![
        int64_list_val(tags),
        int64_list_val(ints),
        float64_list_val(floats),
        string_list_val(texts),
        blob_list_val(blobs),
    ]
}

fn pack_named(entries: &[(&str, SqlValue)]) -> Vec<Value> {
    let names: Vec<String> = entries.iter().map(|(k, _)| (*k).to_string()).collect();
    let values: Vec<SqlValue> = entries.iter().map(|(_, v)| v.clone()).collect();
    let mut out = vec![string_list_val(names)];
    out.extend(pack_positional(&values));
    out
}

fn open_memory() -> i64 {
    let res = call(
        "sqlite::__aura_open",
        vec![str_val(""), int_val(OPEN_MEMORY)],
    )
    .unwrap();
    expect_ok_int(res)
}

struct TempDbDir {
    path: PathBuf,
}

impl TempDbDir {
    fn new(label: &str) -> Self {
        let unique = format!(
            "aura-sqlite-test-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn db_path(&self, name: &str) -> String {
        self.path.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDbDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn version_and_dispatch_table() {
    let version = call("sqlite::__aura_version", vec![int_val(0)]).unwrap();
    match version {
        Value::String(text) => assert!(text.starts_with("3."), "unexpected sqlite version: {text}"),
        other => panic!("expected version string, got {other:?}"),
    }
    assert!(sqlite_host_function("sqlite::__aura_unknown").is_none());
}

#[test]
fn open_modes_file_persistence_and_read_only() {
    let temp = TempDbDir::new("open-modes");
    let db_file = temp.db_path("store.db");

    // Read-only on missing file fails with SQLITE_CANTOPEN (14).
    let (status, code, _) = expect_err_tuple(
        call(
            "sqlite::__aura_open",
            vec![str_val(&db_file), int_val(OPEN_READ_ONLY)],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_SQLITE);
    assert_eq!(code, 14);

    // Invalid open mode fails with InvalidArgument.
    let (status, _, _) = expect_err_tuple(
        call("sqlite::__aura_open", vec![str_val(&db_file), int_val(99)]).unwrap(),
    );
    assert_eq!(status, STATUS_INVALID_ARGUMENT);

    // Create and populate file-backed DB.
    let conn = expect_ok_int(
        call(
            "sqlite::__aura_open",
            vec![str_val(&db_file), int_val(OPEN_READ_WRITE_CREATE)],
        )
        .unwrap(),
    );
    assert_eq!(
        call("sqlite::__aura_is_closed", vec![int_val(conn)]).unwrap(),
        Value::Bool(false)
    );
    expect_ok_unit(
        call(
            "sqlite::__aura_execute_batch",
            vec![
                int_val(conn),
                int_val(0),
                str_val("CREATE TABLE kv (k TEXT PRIMARY KEY, v INTEGER);"),
            ],
        )
        .unwrap(),
    );
    let mut exec_args = vec![
        int_val(conn),
        int_val(0),
        str_val("INSERT INTO kv (k, v) VALUES (?, ?)"),
    ];
    exec_args.extend(pack_positional(&[
        SqlValue::Text("answer".into()),
        SqlValue::Int(42),
    ]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_execute", exec_args).unwrap()),
        1
    );
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_changes", vec![int_val(conn), int_val(0)]).unwrap()),
        1
    );
    assert_eq!(
        expect_ok_int(
            call(
                "sqlite::__aura_last_insert_rowid",
                vec![int_val(conn), int_val(0)]
            )
            .unwrap()
        ),
        1
    );
    call("sqlite::__aura_close", vec![int_val(conn)]).unwrap();
    call("sqlite::__aura_close", vec![int_val(conn)]).unwrap();
    assert_eq!(
        call("sqlite::__aura_is_closed", vec![int_val(conn)]).unwrap(),
        Value::Bool(true)
    );

    // Reopen read-only and verify reads succeed while writes fail with SQLITE_READONLY (8).
    let ro = expect_ok_int(
        call(
            "sqlite::__aura_open",
            vec![str_val(&db_file), int_val(OPEN_READ_ONLY)],
        )
        .unwrap(),
    );
    let stmt = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![int_val(ro), int_val(0), str_val("SELECT k, v FROM kv")],
        )
        .unwrap(),
    );
    let mut q_args = vec![int_val(ro), int_val(stmt)];
    q_args.extend(pack_positional(&[]));
    let rows = expect_tuple(call("sqlite::__aura_stmt_query", q_args).unwrap());
    assert_eq!(expect_int(&rows[0]), STATUS_OK);
    assert_eq!(expect_int(&rows[4]), 1);

    let mut ro_write = vec![
        int_val(ro),
        int_val(0),
        str_val("INSERT INTO kv (k, v) VALUES (?, ?)"),
    ];
    ro_write.extend(pack_positional(&[
        SqlValue::Text("fail".into()),
        SqlValue::Int(1),
    ]));
    let (status, code, _) = expect_err_tuple(call("sqlite::__aura_execute", ro_write).unwrap());
    assert_eq!(status, STATUS_SQLITE);
    assert_eq!(code, 8);

    // Closing connection cleans up open statements.
    call("sqlite::__aura_close", vec![int_val(ro)]).unwrap();
    let (status, _, _) = expect_err_tuple(
        call(
            "sqlite::__aura_stmt_reset",
            vec![int_val(ro), int_val(stmt)],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_CLOSED);
}

#[test]
fn all_value_types_empty_strings_blobs_and_streaming() {
    let conn = open_memory();
    expect_ok_unit(
        call(
            "sqlite::__aura_execute_batch",
            vec![
                int_val(conn),
                int_val(0),
                str_val("CREATE TABLE types (a INTEGER, b REAL, c TEXT, d BLOB, e TEXT);"),
            ],
        )
        .unwrap(),
    );

    let insert = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![
                int_val(conn),
                int_val(0),
                str_val("INSERT INTO types (a, b, c, d, e) VALUES (?, ?, ?, ?, ?)"),
            ],
        )
        .unwrap(),
    );
    assert_eq!(
        expect_ok_int(
            call(
                "sqlite::__aura_stmt_parameter_count",
                vec![int_val(conn), int_val(insert)]
            )
            .unwrap()
        ),
        5
    );
    assert_eq!(
        expect_ok_int(
            call(
                "sqlite::__aura_stmt_column_count",
                vec![int_val(conn), int_val(insert)]
            )
            .unwrap()
        ),
        0
    );

    let mut row1 = vec![int_val(conn), int_val(insert)];
    row1.extend(pack_positional(&[
        SqlValue::Int(-9_000_000_000_000),
        SqlValue::Float(3.25),
        SqlValue::Text("hello".into()),
        SqlValue::Blob(vec![0, 1, 2, 255]),
        SqlValue::Null,
    ]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_stmt_execute", row1).unwrap()),
        1
    );

    let mut row2 = vec![int_val(conn), int_val(insert)];
    row2.extend(pack_positional(&[
        SqlValue::Int(0),
        SqlValue::Float(0.0),
        SqlValue::Text(String::new()),
        SqlValue::Blob(Vec::new()),
        SqlValue::Text(String::new()),
    ]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_stmt_execute", row2).unwrap()),
        1
    );

    // Non-packed uint8 list in blob list.
    let boxed_blob_list = Value::Vec(VecValue {
        element_type: blob_shared_type(),
        elements: vec![Value::Vec(VecValue {
            element_type: SharedType::named("uint8"),
            elements: vec![int_val(7), int_val(8)].into_iter().collect(),
            str_view: Default::default(),
        })]
        .into_iter()
        .collect(),
        str_view: Default::default(),
    });
    let row3 = vec![
        int_val(conn),
        int_val(insert),
        int64_list_val(vec![TAG_INT, TAG_FLOAT, TAG_TEXT, TAG_BLOB, TAG_NULL]),
        int64_list_val(vec![1]),
        float64_list_val(vec![1.0]),
        string_list_val(vec!["b".into()]),
        boxed_blob_list,
    ];
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_stmt_execute", row3).unwrap()),
        1
    );

    let select = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![
                int_val(conn),
                int_val(0),
                str_val("SELECT a, b, c, d, e FROM types ORDER BY rowid"),
            ],
        )
        .unwrap(),
    );
    let names_tuple = expect_tuple(
        call(
            "sqlite::__aura_stmt_column_names",
            vec![int_val(conn), int_val(select)],
        )
        .unwrap(),
    );
    assert_eq!(expect_int(&names_tuple[0]), STATUS_OK);
    assert!(matches!(&names_tuple[3], Value::Vec(list) if list.elements.len() == 5));

    let mut bind_args = vec![int_val(conn), int_val(select)];
    bind_args.extend(pack_positional(&[]));
    expect_ok_unit(call("sqlite::__aura_stmt_bind", bind_args).unwrap());

    let mut streamed = 0;
    loop {
        let step = expect_tuple(
            call(
                "sqlite::__aura_stmt_step",
                vec![int_val(conn), int_val(select)],
            )
            .unwrap(),
        );
        let status = expect_int(&step[0]);
        if status == STATUS_DONE {
            break;
        }
        assert_eq!(status, STATUS_OK);
        assert_eq!(expect_int(&step[4]), 1);
        if streamed == 1 {
            // Empty text & blob stayed TAG_TEXT and TAG_BLOB, not TAG_NULL.
            let decoded = decode_packed_values("test", &step, 5).unwrap();
            assert_eq!(decoded[2], SqlValue::Text(String::new()));
            assert_eq!(decoded[3], SqlValue::Blob(Vec::new()));
        }
        streamed += 1;
    }
    assert_eq!(streamed, 3);

    // Stepping after DONE stays STATUS_DONE until reset.
    let done_again = expect_tuple(
        call(
            "sqlite::__aura_stmt_step",
            vec![int_val(conn), int_val(select)],
        )
        .unwrap(),
    );
    assert_eq!(expect_int(&done_again[0]), STATUS_DONE);

    expect_ok_unit(
        call(
            "sqlite::__aura_stmt_reset",
            vec![int_val(conn), int_val(select)],
        )
        .unwrap(),
    );
    let first_again = expect_tuple(
        call(
            "sqlite::__aura_stmt_step",
            vec![int_val(conn), int_val(select)],
        )
        .unwrap(),
    );
    assert_eq!(expect_int(&first_again[0]), STATUS_OK);

    call(
        "sqlite::__aura_stmt_close",
        vec![int_val(conn), int_val(insert)],
    )
    .unwrap();
    call(
        "sqlite::__aura_stmt_close",
        vec![int_val(conn), int_val(select)],
    )
    .unwrap();
    let (status, _, _) = expect_err_tuple(
        call(
            "sqlite::__aura_stmt_step",
            vec![int_val(conn), int_val(select)],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_CLOSED);

    call("sqlite::__aura_close", vec![int_val(conn)]).unwrap();
}

#[test]
fn named_parameters_and_validation_errors() {
    let conn = open_memory();
    expect_ok_unit(
        call(
            "sqlite::__aura_execute_batch",
            vec![
                int_val(conn),
                int_val(0),
                str_val(
                    "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT UNIQUE, age INTEGER);",
                ),
            ],
        )
        .unwrap(),
    );

    let mut ins1 = vec![
        int_val(conn),
        int_val(0),
        str_val("INSERT INTO users (name, age) VALUES (:name, @age)"),
    ];
    ins1.extend(pack_named(&[
        (":name", SqlValue::Text("alice".into())),
        ("@age", SqlValue::Int(30)),
    ]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_execute_named", ins1).unwrap()),
        1
    );

    let mut ins2 = vec![
        int_val(conn),
        int_val(0),
        str_val("INSERT INTO users (name, age) VALUES ($name, :age)"),
    ];
    ins2.extend(pack_named(&[
        ("name", SqlValue::Text("bob".into())),
        ("age", SqlValue::Int(25)),
    ]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_execute_named", ins2).unwrap()),
        1
    );

    let stmt = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![
                int_val(conn),
                int_val(0),
                str_val("SELECT name, age FROM users WHERE age >= :min_age OR name = :min_age"),
            ],
        )
        .unwrap(),
    );
    let mut qn = vec![int_val(conn), int_val(stmt)];
    qn.extend(pack_named(&[(":min_age", SqlValue::Int(28))]));
    let rows = expect_tuple(call("sqlite::__aura_stmt_query_named", qn).unwrap());
    assert_eq!(expect_int(&rows[0]), STATUS_OK);
    assert_eq!(expect_int(&rows[4]), 1);

    let upd = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![
                int_val(conn),
                int_val(0),
                str_val("UPDATE users SET age = :age WHERE name = :name"),
            ],
        )
        .unwrap(),
    );
    let mut en = vec![int_val(conn), int_val(upd)];
    en.extend(pack_named(&[
        ("age", SqlValue::Int(31)),
        ("name", SqlValue::Text("alice".into())),
    ]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_stmt_execute_named", en).unwrap()),
        1
    );

    let mut bn = vec![int_val(conn), int_val(stmt)];
    bn.extend(pack_named(&[("min_age", SqlValue::Int(20))]));
    expect_ok_unit(call("sqlite::__aura_stmt_bind_named", bn).unwrap());

    for bad_named in [
        vec![(":nope", SqlValue::Int(1))],
        vec![("nope", SqlValue::Int(1))],
        vec![
            (":min_age", SqlValue::Int(1)),
            ("min_age", SqlValue::Int(2)),
        ],
        vec![("", SqlValue::Int(1))],
    ] {
        let mut args = vec![int_val(conn), int_val(stmt)];
        args.extend(pack_named(&bad_named));
        let (status, _, _) =
            expect_err_tuple(call("sqlite::__aura_stmt_bind_named", args).unwrap());
        assert_eq!(status, STATUS_INVALID_ARGUMENT);
    }

    let mut missing = vec![int_val(conn), int_val(upd)];
    missing.extend(pack_named(&[(":age", SqlValue::Int(10))]));
    let (status, _, _) = expect_err_tuple(call("sqlite::__aura_stmt_bind_named", missing).unwrap());
    assert_eq!(status, STATUS_INVALID_ARGUMENT);

    let mut ambig = vec![int_val(conn), int_val(0), str_val("SELECT :x, @x")];
    ambig.extend(pack_named(&[("x", SqlValue::Int(1))]));
    let (status, _, _) = expect_err_tuple(call("sqlite::__aura_execute_named", ambig).unwrap());
    assert_eq!(status, STATUS_INVALID_ARGUMENT);

    let mut count_err = vec![int_val(conn), int_val(0), str_val("SELECT ?, ?")];
    count_err.extend(pack_positional(&[SqlValue::Int(1)]));
    let (status, _, _) = expect_err_tuple(call("sqlite::__aura_execute", count_err).unwrap());
    assert_eq!(status, STATUS_INVALID_ARGUMENT);

    for bad_sql in [
        "",
        "   -- just a comment",
        "SELECT 1; SELECT 2",
        "SELECT 1; /* unclosed",
        "SELECT 1\0",
    ] {
        let (status, _, _) = expect_err_tuple(
            call(
                "sqlite::__aura_prepare",
                vec![int_val(conn), int_val(0), str_val(bad_sql)],
            )
            .unwrap(),
        );
        assert_eq!(status, STATUS_INVALID_ARGUMENT, "sql={bad_sql:?}");
    }

    let ok_comment = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![
                int_val(conn),
                int_val(0),
                str_val("SELECT 1; -- trailing\n /* block */ "),
            ],
        )
        .unwrap(),
    );
    call(
        "sqlite::__aura_stmt_close",
        vec![int_val(conn), int_val(ok_comment)],
    )
    .unwrap();

    let (status, _, _) = expect_err_tuple(
        call(
            "sqlite::__aura_execute_batch",
            vec![int_val(conn), int_val(0), str_val("SELECT 1;\0")],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_INVALID_ARGUMENT);

    // Constraint violation returns STATUS_CONSTRAINT with primary 19 and extended 2067 (UNIQUE).
    let mut dup = vec![
        int_val(conn),
        int_val(0),
        str_val("INSERT INTO users (name, age) VALUES (?, ?)"),
    ];
    dup.extend(pack_positional(&[
        SqlValue::Text("alice".into()),
        SqlValue::Int(99),
    ]));
    let (status, code, extended) = expect_err_tuple(call("sqlite::__aura_execute", dup).unwrap());
    assert_eq!(status, STATUS_CONSTRAINT);
    assert_eq!(code, SQLITE_CONSTRAINT);
    assert_eq!(extended, 2067);

    // SQL syntax error returns STATUS_SQLITE with code 1.
    let (status, code, _) = expect_err_tuple(
        call(
            "sqlite::__aura_prepare",
            vec![int_val(conn), int_val(0), str_val("SELEC 1")],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_SQLITE);
    assert_eq!(code, 1);

    call("sqlite::__aura_close", vec![int_val(conn)]).unwrap();
}

#[test]
fn transactions_commit_rollback_drop_and_busy_timeout() {
    let temp = TempDbDir::new("tx-busy");
    let db_file = temp.db_path("busy.db");

    let conn1 = expect_ok_int(
        call(
            "sqlite::__aura_open",
            vec![str_val(&db_file), int_val(OPEN_READ_WRITE_CREATE)],
        )
        .unwrap(),
    );
    expect_ok_unit(
        call(
            "sqlite::__aura_execute_batch",
            vec![
                int_val(conn1),
                int_val(0),
                str_val("CREATE TABLE log (msg TEXT NOT NULL);"),
            ],
        )
        .unwrap(),
    );

    expect_ok_unit(
        call(
            "sqlite::__aura_busy_timeout",
            vec![int_val(conn1), Value::Duration(50_000_000)],
        )
        .unwrap(),
    );
    assert_eq!(
        expect_err_tuple(
            call(
                "sqlite::__aura_busy_timeout",
                vec![int_val(conn1), Value::Duration(-1)]
            )
            .unwrap()
        )
        .0,
        STATUS_INVALID_ARGUMENT
    );
    assert_eq!(
        expect_err_tuple(
            call(
                "sqlite::__aura_busy_timeout",
                vec![
                    int_val(conn1),
                    Value::Duration(i128::from(i32::MAX) * 2_000_000)
                ],
            )
            .unwrap()
        )
        .0,
        STATUS_INVALID_ARGUMENT
    );
    assert_eq!(
        expect_err_tuple(
            call("sqlite::__aura_tx_begin", vec![int_val(conn1), int_val(7)]).unwrap()
        )
        .0,
        STATUS_INVALID_ARGUMENT
    );

    assert_eq!(
        expect_ok_int(call("sqlite::__aura_in_transaction", vec![int_val(conn1)]).unwrap()),
        0
    );
    let tx1 = expect_ok_int(
        call(
            "sqlite::__aura_tx_begin",
            vec![int_val(conn1), int_val(TX_DEFERRED)],
        )
        .unwrap(),
    );
    assert_eq!(
        call(
            "sqlite::__aura_tx_is_active",
            vec![int_val(conn1), int_val(tx1)]
        )
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_in_transaction", vec![int_val(conn1)]).unwrap()),
        1
    );
    assert_eq!(
        expect_err_tuple(
            call(
                "sqlite::__aura_tx_begin",
                vec![int_val(conn1), int_val(TX_DEFERRED)]
            )
            .unwrap()
        )
        .0,
        STATUS_SQLITE
    );

    let mut ins = vec![
        int_val(conn1),
        int_val(tx1),
        str_val("INSERT INTO log (msg) VALUES (?)"),
    ];
    ins.extend(pack_positional(&[SqlValue::Text("committed".into())]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_execute", ins).unwrap()),
        1
    );
    expect_ok_unit(
        call(
            "sqlite::__aura_tx_commit",
            vec![int_val(conn1), int_val(tx1)],
        )
        .unwrap(),
    );
    assert_eq!(
        call(
            "sqlite::__aura_tx_is_active",
            vec![int_val(conn1), int_val(tx1)]
        )
        .unwrap(),
        Value::Bool(false)
    );
    assert_eq!(
        expect_err_tuple(
            call(
                "sqlite::__aura_tx_commit",
                vec![int_val(conn1), int_val(tx1)]
            )
            .unwrap()
        )
        .0,
        STATUS_CLOSED
    );

    let mut stale = vec![
        int_val(conn1),
        int_val(tx1),
        str_val("INSERT INTO log (msg) VALUES (?)"),
    ];
    stale.extend(pack_positional(&[SqlValue::Text("stale".into())]));
    assert_eq!(
        expect_err_tuple(call("sqlite::__aura_execute", stale).unwrap()).0,
        STATUS_CLOSED
    );

    // Explicit rollback + busy contention on second connection.
    let tx2 = expect_ok_int(
        call(
            "sqlite::__aura_tx_begin",
            vec![int_val(conn1), int_val(TX_IMMEDIATE)],
        )
        .unwrap(),
    );
    let mut ins2 = vec![
        int_val(conn1),
        int_val(tx2),
        str_val("INSERT INTO log (msg) VALUES (?)"),
    ];
    ins2.extend(pack_positional(&[SqlValue::Text("rolled-back".into())]));
    expect_ok_int(call("sqlite::__aura_execute", ins2).unwrap());

    let conn2 = expect_ok_int(
        call(
            "sqlite::__aura_open",
            vec![str_val(&db_file), int_val(OPEN_READ_WRITE_CREATE)],
        )
        .unwrap(),
    );
    expect_ok_unit(
        call(
            "sqlite::__aura_busy_timeout",
            vec![int_val(conn2), Value::Duration(0)],
        )
        .unwrap(),
    );
    let (status, code, _) = expect_err_tuple(
        call(
            "sqlite::__aura_tx_begin",
            vec![int_val(conn2), int_val(TX_IMMEDIATE)],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_BUSY);
    assert_eq!(code, SQLITE_BUSY);
    call("sqlite::__aura_close", vec![int_val(conn2)]).unwrap();

    expect_ok_unit(
        call(
            "sqlite::__aura_tx_rollback",
            vec![int_val(conn1), int_val(tx2)],
        )
        .unwrap(),
    );

    // Drop rollback (`tx_finish_drop`).
    let tx3 = expect_ok_int(
        call(
            "sqlite::__aura_tx_begin",
            vec![int_val(conn1), int_val(TX_DEFERRED)],
        )
        .unwrap(),
    );
    let mut ins3 = vec![
        int_val(conn1),
        int_val(tx3),
        str_val("INSERT INTO log (msg) VALUES (?)"),
    ];
    ins3.extend(pack_positional(&[SqlValue::Text(
        "auto-rolled-back".into(),
    )]));
    expect_ok_int(call("sqlite::__aura_execute", ins3).unwrap());
    call(
        "sqlite::__aura_tx_finish_drop",
        vec![int_val(conn1), int_val(tx3)],
    )
    .unwrap();
    call(
        "sqlite::__aura_tx_finish_drop",
        vec![int_val(conn1), int_val(tx3)],
    )
    .unwrap();

    let select = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![int_val(conn1), int_val(0), str_val("SELECT msg FROM log")],
        )
        .unwrap(),
    );
    let mut q = vec![int_val(conn1), int_val(select)];
    q.extend(pack_positional(&[]));
    let rows = expect_tuple(call("sqlite::__aura_stmt_query", q).unwrap());
    assert_eq!(expect_int(&rows[4]), 1);

    let _tx4 = expect_ok_int(
        call(
            "sqlite::__aura_tx_begin",
            vec![int_val(conn1), int_val(TX_DEFERRED)],
        )
        .unwrap(),
    );
    call("sqlite::__aura_close", vec![int_val(conn1)]).unwrap();
    assert_eq!(
        call(
            "sqlite::__aura_tx_is_active",
            vec![int_val(conn1), int_val(tx3)]
        )
        .unwrap(),
        Value::Bool(false)
    );
}

#[test]
fn runtime_arity_and_argument_type_diagnostics() {
    assert!(call("sqlite::__aura_version", vec![]).is_err());
    assert!(call("sqlite::__aura_version", vec![str_val("bad")]).is_err());
    assert!(call("sqlite::__aura_open", vec![int_val(1), int_val(0)]).is_err());
    assert!(call("sqlite::__aura_open", vec![str_val("x"), str_val("y")]).is_err());
    assert!(call("sqlite::__aura_busy_timeout", vec![int_val(1), int_val(1)]).is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![int_val(1), int_val(0), str_val("SELECT 1"), int_val(0)],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute_named",
        vec![int_val(1), int_val(0), str_val("SELECT 1"), int_val(0)],
    )
    .is_err());

    let conn = open_memory();
    // Malformed packed payloads (bad tag, missing int/float/text/blob, bad element types, name length mismatch).
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT ?"),
            int64_list_val(vec![99]),
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    for tag in [TAG_INT, TAG_FLOAT, TAG_TEXT, TAG_BLOB] {
        assert!(call(
            "sqlite::__aura_execute",
            vec![
                int_val(conn),
                int_val(0),
                str_val("SELECT ?"),
                int64_list_val(vec![tag]),
                int64_list_val(vec![]),
                float64_list_val(vec![]),
                string_list_val(vec![]),
                blob_list_val(vec![]),
            ],
        )
        .is_err());
    }
    assert!(call(
        "sqlite::__aura_execute_named",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT :a"),
            string_list_val(vec![":a".into(), ":b".into()]),
            int64_list_val(vec![TAG_NULL]),
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    call("sqlite::__aura_close", vec![int_val(conn)]).unwrap();
}

#[test]
fn edge_case_error_paths_and_step_failures() {
    // Non-SqliteFailure rusqlite error mapping.
    let mapped = SqliteHostError::from_rusqlite(rusqlite::Error::InvalidQuery);
    let (status, code, ext, msg) = mapped.wire_parts();
    assert_eq!((status, code, ext), (STATUS_SQLITE, 1, 1));
    assert!(!msg.is_empty());

    // Zero/negative connection handles.
    assert_eq!(
        call("sqlite::__aura_is_closed", vec![int_val(0)]).unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        call("sqlite::__aura_close", vec![int_val(-1)]).unwrap(),
        Value::Unit
    );
    assert_eq!(
        call("sqlite::__aura_stmt_close", vec![int_val(0), int_val(1)]).unwrap(),
        Value::Unit
    );
    assert_eq!(
        call(
            "sqlite::__aura_tx_finish_drop",
            vec![int_val(0), int_val(1)]
        )
        .unwrap(),
        Value::Unit
    );

    // tail_has_sql comment handling.
    assert!(!tail_has_sql("   -- comment\n/* block */  "));
    assert!(tail_has_sql("/* unclosed"));
    assert!(tail_has_sql(" -- ok\n SELECT 1"));

    let conn = open_memory();

    // Huge i128 duration overflows u64 millis conversion.
    let (status, _, _) = expect_err_tuple(
        call(
            "sqlite::__aura_busy_timeout",
            vec![int_val(conn), Value::Duration(i128::MAX)],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_INVALID_ARGUMENT);

    // step_stmt_to_completion drains SQLITE_ROW cleanly when executing a SELECT.
    let mut sel_exec = vec![int_val(conn), int_val(0), str_val("SELECT 1, 2")];
    sel_exec.extend(pack_positional(&[]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_execute", sel_exec).unwrap()),
        0
    );

    // Mixed unnamed `?` + named `:a` missing the unnamed parameter reports `?1`.
    let mut mixed = vec![int_val(conn), int_val(0), str_val("SELECT ?, :a")];
    mixed.extend(pack_named(&[(":a", SqlValue::Int(7))]));
    let (status, _, _, msg) = {
        let t = expect_tuple(call("sqlite::__aura_execute_named", mixed).unwrap());
        (
            expect_int(&t[0]),
            expect_int(&t[1]),
            expect_int(&t[2]),
            match &t[4] {
                Value::String(s) => s.to_string(),
                other => panic!("expected string, got {other:?}"),
            },
        )
    };
    assert_eq!(status, STATUS_INVALID_ARGUMENT);
    assert!(msg.contains("?1"), "unexpected message: {msg}");

    // Step errors in query_stmt_all_rows and step_stmt_one_row via INSERT ... RETURNING.
    expect_ok_unit(
        call(
            "sqlite::__aura_execute_batch",
            vec![
                int_val(conn),
                int_val(0),
                str_val(
                    "PRAGMA foreign_keys = ON;\
                     CREATE TABLE uniq (id INTEGER PRIMARY KEY);\
                     INSERT INTO uniq (id) VALUES (1);\
                     CREATE TABLE parent (id INTEGER PRIMARY KEY);\
                     CREATE TABLE child (pid INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);",
                ),
            ],
        )
        .unwrap(),
    );

    let ins_ret = expect_ok_int(
        call(
            "sqlite::__aura_prepare",
            vec![
                int_val(conn),
                int_val(0),
                str_val("INSERT INTO uniq (id) VALUES (?) RETURNING id"),
            ],
        )
        .unwrap(),
    );
    // query_stmt_all_rows error path -> rows_outcome(Err(..))
    let mut q_dup = vec![int_val(conn), int_val(ins_ret)];
    q_dup.extend(pack_positional(&[SqlValue::Int(1)]));
    let (status, code, _) = expect_err_tuple(call("sqlite::__aura_stmt_query", q_dup).unwrap());
    assert_eq!((status, code), (STATUS_CONSTRAINT, 19));

    // step_stmt_one_row error path -> step_outcome(Err(..))
    let mut b_dup = vec![int_val(conn), int_val(ins_ret)];
    b_dup.extend(pack_positional(&[SqlValue::Int(1)]));
    expect_ok_unit(call("sqlite::__aura_stmt_bind", b_dup).unwrap());
    let (status, code, _) = expect_err_tuple(
        call(
            "sqlite::__aura_stmt_step",
            vec![int_val(conn), int_val(ins_ret)],
        )
        .unwrap(),
    );
    assert_eq!((status, code), (STATUS_CONSTRAINT, 19));

    // Closed statement column_names -> string_list_outcome(Err(..))
    call(
        "sqlite::__aura_stmt_close",
        vec![int_val(conn), int_val(ins_ret)],
    )
    .unwrap();
    let (status, _, _) = expect_err_tuple(
        call(
            "sqlite::__aura_stmt_column_names",
            vec![int_val(conn), int_val(ins_ret)],
        )
        .unwrap(),
    );
    assert_eq!(status, STATUS_CLOSED);

    // Deferred FK failure during COMMIT exercises host_sqlite_tx_commit Err branch.
    let tx = expect_ok_int(
        call(
            "sqlite::__aura_tx_begin",
            vec![int_val(conn), int_val(TX_DEFERRED)],
        )
        .unwrap(),
    );
    let mut orphan = vec![
        int_val(conn),
        int_val(tx),
        str_val("INSERT INTO child (pid) VALUES (?)"),
    ];
    orphan.extend(pack_positional(&[SqlValue::Int(999)]));
    assert_eq!(
        expect_ok_int(call("sqlite::__aura_execute", orphan).unwrap()),
        1
    );
    let (status, code, _) = expect_err_tuple(
        call("sqlite::__aura_tx_commit", vec![int_val(conn), int_val(tx)]).unwrap(),
    );
    assert_eq!((status, code), (STATUS_CONSTRAINT, 19));
    // Clean up transaction on drop if still active, then verify drop on finished tx is a no-op.
    call(
        "sqlite::__aura_tx_finish_drop",
        vec![int_val(conn), int_val(tx)],
    )
    .unwrap();
    call(
        "sqlite::__aura_tx_finish_drop",
        vec![int_val(conn), int_val(tx)],
    )
    .unwrap();

    call("sqlite::__aura_close", vec![int_val(conn)]).unwrap();
}

#[test]
fn wire_decoder_rejects_malformed_containers_and_elements() {
    let conn = open_memory();
    let bad_vec_of_bool = Value::Vec(VecValue {
        element_type: SharedType::named("bool"),
        elements: vec![Value::Bool(true)].into_iter().collect(),
        str_view: Default::default(),
    });
    let overflow_int_vec = Value::Vec(VecValue {
        element_type: SharedType::named("int128"),
        elements: vec![Value::Int(IntegerValue::from_signed(i128::MAX))]
            .into_iter()
            .collect(),
        str_view: Default::default(),
    });
    let bad_blob_outer = Value::Vec(VecValue {
        element_type: SharedType::named("int64"),
        elements: vec![int_val(1)].into_iter().collect(),
        str_view: Default::default(),
    });
    let bad_blob_elem_type = Value::Vec(VecValue {
        element_type: blob_shared_type(),
        elements: vec![bad_vec_of_bool.clone()].into_iter().collect(),
        str_view: Default::default(),
    });
    let bad_blob_elem_range = Value::Vec(VecValue {
        element_type: blob_shared_type(),
        elements: vec![Value::Vec(VecValue {
            element_type: SharedType::named("int64"),
            elements: vec![int_val(256)].into_iter().collect(),
            str_view: Default::default(),
        })]
        .into_iter()
        .collect(),
        str_view: Default::default(),
    });

    // Non-list containers for tags, ints, floats, texts, blobs.
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            int_val(0),
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            int64_list_val(vec![]),
            int_val(0),
            float64_list_val(vec![]),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            int64_list_val(vec![]),
            int64_list_val(vec![]),
            int_val(0),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            int64_list_val(vec![]),
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            int_val(0),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            int64_list_val(vec![]),
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            string_list_val(vec![]),
            int_val(0),
        ],
    )
    .is_err());

    // Wrong element types inside each packed list.
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            bad_vec_of_bool.clone(),
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            overflow_int_vec,
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            int64_list_val(vec![]),
            int64_list_val(vec![]),
            bad_vec_of_bool.clone(),
            string_list_val(vec![]),
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    assert!(call(
        "sqlite::__aura_execute",
        vec![
            int_val(conn),
            int_val(0),
            str_val("SELECT 1"),
            int64_list_val(vec![]),
            int64_list_val(vec![]),
            float64_list_val(vec![]),
            bad_vec_of_bool,
            blob_list_val(vec![]),
        ],
    )
    .is_err());
    for bad_blob in [bad_blob_outer, bad_blob_elem_type, bad_blob_elem_range] {
        assert!(call(
            "sqlite::__aura_execute",
            vec![
                int_val(conn),
                int_val(0),
                str_val("SELECT 1"),
                int64_list_val(vec![]),
                int64_list_val(vec![]),
                float64_list_val(vec![]),
                string_list_val(vec![]),
                bad_blob,
            ],
        )
        .is_err());
    }
    call("sqlite::__aura_close", vec![int_val(conn)]).unwrap();
}
