-- The write-ahead log, checked by hand. A frame is 4,112 bytes.
.stats
CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT);
.stats
INSERT INTO t VALUES (1, 'a'), (2, 'b');
INSERT INTO t VALUES (3, 'c');
.stats
.reopen
SELECT * FROM t;
BEGIN;
INSERT INTO t VALUES (4, 'lost');
SELECT COUNT(*) FROM t;
.reopen
SELECT COUNT(*) FROM t;
COMMIT;
INSERT INTO t VALUES (5, 'torn');
.cut 1
SELECT * FROM t;
.stats
INSERT INTO t VALUES (6, 'after the cut');
.reopen
SELECT * FROM t;
CHECKPOINT;
.stats
.reopen
SELECT COUNT(*) FROM t;
.stats
DELETE FROM t WHERE id = 1;
.stats
DELETE FROM t WHERE id = 1;
UPDATE t SET v = v WHERE id = 2;
.stats
.cut 4113
SELECT id FROM t;
CREATE INDEX t_v ON t (v);
.stats
DROP INDEX t_v;
.stats
CREATE TABLE u (a TEXT UNIQUE);
.stats
DROP TABLE t;
.stats
.cut 100000
.stats
SELECT COUNT(*) FROM t;
.check
