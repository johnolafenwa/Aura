"""Known histories and a direct model of the generated document changes."""
import subprocess
import sys
import tempfile
from functools import lru_cache
import random
from pathlib import Path

MOD = 1000000007


def digest(tree):
    value = 0
    for name in sorted(tree):
        for byte in f"{name}={tree[name]}\n".encode("ascii"):
            value = (31 * value + byte) % MOD
    return value


def benchmark(n):
    docs = {f"doc/{k}": f"title{k}|body0|footer0" for k in range(16)}
    h = 0
    for i in range(1, n + 1):
        k = i % 16
        docs[f"doc/{k}"] = f"title{k}|body{i}|footer{i}"
        h = (131 * h + digest(docs) + 1 + i * 3) % MOD
    h = (h + digest(docs)) % MOD
    return (f"revision_store rounds={n} commits={1+3*n} blobs={16+3*n} "
            f"files={n} added={n} removed={n} checksum={h}")


def transcript(text):
    inputs, answers = [], []
    for row in text.strip().splitlines():
        cmd, _, answer = row.strip().partition(" => ")
        inputs.append(cmd)
        answers.append(answer or "ok")
    return "\n".join(inputs) + "\n", "\n".join(answers) + "\n"


def edits(before, after):
    """Minimize the number of tokens. Keep equal lines and prefer deletion."""
    @lru_cache(None)
    def align(i, j):
        if i == len(before):
            return [("+" + c, None) for c in after[j:]]
        if j == len(after):
            return [("-" + c, None) for c in before[i:]]
        if before[i] == after[j]:
            return [("=" + before[i], i)] + align(i + 1, j + 1)
        delete = align(i + 1, j)
        insert = align(i, j + 1)
        if len(delete) <= len(insert):
            return [("-" + before[i], None)] + delete
        return [("+" + after[j], None)] + insert

    return align(0, 0)


def repeated_lines():
    """A small alphabet produces ambiguous alignments across a long history."""
    rng = random.Random(73)
    before = ""
    owners = []
    for revision in range(1, 101):
        after = before
        while after == before:
            after = "".join(rng.choices("abcd", k=rng.randint(1, 9)))
        changes = edits(before, after)
        patch = ",".join(token for token, _ in changes)
        added = sum(token.startswith("+") for token, _ in changes)
        removed = sum(token.startswith("-") for token, _ in changes)
        owners = [
            revision if token.startswith("+") else owners[index]
            for token, index in changes if not token.startswith("-")
        ]
        yield "write f " + "|".join(after)
        yield "stage *"
        yield f"commit test{revision} => commit {revision}"
        yield f"diff HEAD~1 HEAD => files=1 added={added} removed={removed}"
        yield "patch HEAD~1 HEAD f => " + patch
        yield "blame HEAD f => " + ",".join(map(str, owners))
        yield "unapply f " + patch
        yield "apply f " + patch
        if revision % 13 == 0:
            yield "checkpoint"
        before = after


def sessions():
    yield ["\n".join(repeated_lines())]
    yield ["""
    write f base
    stage *
    commit rootfile => commit 1
    tag stable 1
    branch other 1
    write f staged
    stage *
    write f dirty
    shelve save
    write f ours
    stage *
    commit ours => commit 2
    switch other
    write f theirs
    stage *
    commit theirs => commit 3
    merge main conflict => conflict f
    write extra staged
    stage extra
    write extra changed
    checkpoint
    status => other@3 staged=1 dirty=1 conflicts=1
    conflict f => base=base ours=theirs theirs=ours
    tags => stable:1
    shelves => save:1
    cat :index extra => staged
    cat :work extra => changed
    checkpoint
    """, """
    branches => main:2,other:3
    abort
    reset stable
    unshelve save
    cat :index f => staged
    cat :work f => dirty
    reachable => commits=2 blobs=4
    verify => ok blobs=6 commits=3 branches=2 tags=1
    """]
    yield ["""
    write doc/a.md one|two
    write doc/b.md z
    write doc/tmp/s.md last
    write doc/tmp/1.txt body
    write main.md root
    write doc2/a.md sibling
    find :work **/*.md,!doc/tmp/**,doc/tmp/s.* => doc/a.md,doc/b.md,doc/tmp/s.md,doc2/a.md,main.md
    find :work doc/[a-z].md => doc/a.md,doc/b.md
    find :work doc/**/[0-9].??? => doc/tmp/1.txt
    find :work doc/[^b].md => doc/a.md
    find :work **/a.md => doc/a.md,doc2/a.md
    find :work doc/** => doc/a.md,doc/b.md,doc/tmp/1.txt,doc/tmp/s.md
    find HEAD a**b => error pattern
    find HEAD [a-] => error pattern
    find HEAD [z-a] => error pattern
    find HEAD doc//x => error pattern
    find HEAD ! => error pattern
    find HEAD [^] => error pattern
    find HEAD ?,,x => error pattern
    tree :work * => doc/:4:16,doc2/:1:7,main.md:4
    tree :work doc => a.md:7,b.md:1,tmp/:2:8
    tree :work doc/missing => -
    track doc/**,!**/tmp/** => tracked 2
    track doc/** => tracked 2
    remove doc/b.md
    track doc/*.md => tracked 1
    ls :index * => doc/a.md,doc/tmp/1.txt,doc/tmp/s.md
    """]
    yield ["""
    write p a|b|c
    stage *
    commit base => commit 1
    write p d|b|c
    stage *
    write p d|b|z
    shelve task
    status => main@1 staged=0 dirty=0 conflicts=0
    shelves => task:1
    checkpoint
    """, """
    unshelve task
    cat :index p => d|b|c
    cat :work p => d|b|z
    reset 1
    write p a|y|c
    stage *
    commit second => commit 2
    unshelve task
    cat :index p => d|y|c
    cat :work p => d|y|z
    reset 1
    write p x|b|c
    stage *
    commit conflict => commit 3
    unshelve task => error conflict
    status => main@3 staged=0 dirty=0 conflicts=0
    discard task
    unshelve task => error missing
    shelve clean => error empty
    """]
    yield ["""
    write p a|b|c
    stage *
    commit base => commit 1
    branch other 1
    write p d|b|c
    stage *
    commit one => commit 2
    write q hello
    stage *
    commit two => commit 3
    switch other
    write p a|b|z
    stage *
    commit side => commit 4
    switch main
    rebase other => rebased 6 applied=2 skipped=0
    cat HEAD p => d|b|z
    log HEAD 6 => 6:two,5:one,4:side,1:base
    rebase other => unchanged 6
    squash 4 joined => commit 7
    history HEAD p => 7
    squash 2 no => error range
    squash 1 no => error range
    reset 0
    rebase 7 => fast 7
    """]
    yield ["""
    branch other HEAD
    write a a
    stage *
    commit a => commit 1
    write b b
    stage *
    commit b => commit 2
    switch other
    write b c
    stage *
    commit c => commit 3
    switch main
    rebase other => error conflict
    verify => ok blobs=3 commits=3 branches=2 tags=0
    status => main@2 staged=0 dirty=0 conflicts=0
    reset 1
    write b c
    stage *
    commit same => commit 4
    rebase other => rebased 5 applied=1 skipped=1
    """]
    yield ["""
    write p a|b|c|d
    stage *
    commit seed => commit 1
    write p x|b|c|y|z
    hunks p => 1:0-1:0+1,2:3-1:3+2
    select p 2
    cat :index p => a|b|c|y|z
    undo p 1
    cat :work p => a|b|c|y|z
    select p 1 => error range
    hunks p => -
    apply p =a,-b,+B,=c,=y,=z
    cat :work p => a|B|c|y|z
    unapply p =a,-b,+B,=c,=y,=z
    apply p =wrong => error context
    apply p * => error patch
    cat :work p => a|b|c|y|z
    remove p
    hunks p => 1:0-5:0+0
    undo p 1
    apply new +test
    select new 1
    cat :index new => test
    unapply new +test
    select new 1,1 => error range
    select new 1
    cat :index new => error missing
    """]
    yield ["""
    write a x|y
    copy a b
    write c x
    copy c d
    copy a z
    stage *
    commit start => commit 1
    duplicates HEAD => a=b=z,c=d
    remove b
    write a x|z
    stage *
    commit next => commit 2
    duplicates HEAD => c=d
    churn HEAD * 2 => a:2:3:1,b:2:2:2,z:1:2:0,c:1:1:0,d:1:1:0
    churn HEAD b 1 => b:1:0:2
    churn HEAD * 0 => -
    """]
    yield ["""
    status => main@0 staged=0 dirty=0 conflicts=0
    verify => ok blobs=0 commits=0 branches=1 tags=0
    commit none => error empty
    write a alpha|beta
    copy a b
    move b dir/b
    stage a
    status => main@0 staged=1 dirty=1 conflicts=0
    cat :work a => alpha|beta
    ls :index * => a
    ls :work dir => dir/b
    grep :work a => a:1,a:2,dir/b:1,dir/b:2
    unstage *
    stage *
    commit one => commit 1
    tag v1 HEAD
    write a x
    stage a
    write a y
    checkpoint
    """, """
    cat :index a => x
    cat :work a => y
    cat v1 a => alpha|beta
    restore a
    cat :work a => x
    unstage a
    restore *
    remove a
    stage a
    commit two => commit 2
    cat HEAD a => error missing
    history HEAD a => 2,1
    verify => ok blobs=3 commits=2 branches=1 tags=1
    reachable => commits=2 blobs=1
    diff v1 HEAD => files=1 added=0 removed=2
    """]
    yield ["""
    write page a|b|c
    stage *
    commit seed => commit 1
    branch side HEAD
    switch side
    write page a|side|c
    stage *
    commit topic => commit 2
    switch main
    write page a|b|main
    stage *
    commit edit => commit 3
    merge side both => merge 4
    cat HEAD page => a|side|main
    log HEAD 4 => 4:both,3:edit,1:seed
    log HEAD 1 => 4:both
    history HEAD page => 4,3,1
    blame HEAD page => 1,4,3
    ancestor 2 HEAD => true
    ancestor HEAD 2 => false
    base 2 3 => 1
    between side HEAD => 4,3
    between HEAD side => -
    merge side again => unchanged 4
    switch side
    merge main again => fast 4
    branches => main:4,side:4
    drop main
    tags => -
    drop side => error current
    """]
    yield ["""
    write p red
    stage *
    commit seed => commit 1
    branch b HEAD
    write p blue
    stage *
    commit ours => commit 2
    switch b
    remove p
    stage *
    commit theirs => commit 3
    merge main x => conflict p
    status => b@3 staged=0 dirty=0 conflicts=1
    switch main => error pending
    abort
    merge main x => conflict p
    checkpoint
    """, """
    conflicts => p
    conflict p => base=red ours=: theirs=blue
    markers p
    cat :work p => OURS|BASE|red|THEIRS|blue|END
    commit incomplete => error unresolved
    resolve p base
    cat :work p => red
    commit fixed => commit 4
    conflict p => error missing
    ancestor 2 4 => true
    conflicts => -
    reset 3
    merge main y => conflict p
    resolve p ours
    commit gone => commit 5
    ls HEAD * => -
    reset 3
    merge main z => conflict p
    resolve p theirs
    cat :index p => blue
    abort
    ls :work * => -
    """]
    yield ["""
    write p a|b|a|d
    stage *
    commit start => commit 1
    write p b|a|a|e
    stage *
    commit change => commit 2
    patch 1 2 p => -a,=b,=a,-d,+a,+e
    diff 1 2 => files=1 added=2 removed=2
    blame HEAD p => 1,1,2,2
    revert 2 undo => commit 3
    cat HEAD p => a|b|a|d
    pick 2 redo => commit 4
    amend edited => commit 5
    log HEAD 9 => 5:edited,3:undo,2:change,1:start
    soft HEAD~1
    status => main@3 staged=1 dirty=0 conflicts=0
    reset 1
    reachable => commits=1 blobs=1
    verify => ok blobs=2 commits=5 branches=1 tags=0
    reset 5
    diff HEAD~1 HEAD => files=1 added=2 removed=2
    """]
    yield ["""
    branch HEAD 0 => error name
    branch one 0
    tag one 0 => error exists
    tag v 9 => error revision
    drop gone => error missing
    switch nowhere => error missing
    reset HEAD~1 => error revision
    pick 0 m => error root
    amend m => error root
    write ../bad a => error path
    write a//b a => error path
    write /bad a => error path
    write z bad||line => error text
    write z good
    copy z z => error exists
    switch one => error dirty
    merge one x => error dirty
    stage *
    commit z => commit 1
    write z b
    stage *
    commit b => commit 2
    write z c
    stage *
    commit c => commit 3
    pick 2 bad => error conflict
    status => main@3 staged=0 dirty=0 conflicts=0
    abort => error pending
    blame 0 z => error missing
    remove absent => error missing
    restore absent => error missing
    stage absent => error missing
    other => error command
    stage => error command
    """]
    yield [f"""
    write z a|b
    write aa xx
    stage *
    commit first => commit 1
    digest HEAD => {digest({'aa': 'xx', 'z': 'a|b'})}
    branch topic HEAD
    switch topic
    write z a|topic
    write aa topic
    stage *
    commit second => commit 2
    switch main
    write z a|main
    write aa main
    stage *
    commit third => commit 3
    merge topic x => conflict aa,z
    resolve aa work
    write z a|resolved
    stage z
    commit fourth => commit 4
    cat HEAD z => a|resolved
    verify => ok blobs=7 commits=4 branches=2 tags=0
    """]


def check(binary, args, expected):
    result = subprocess.run([binary, *args], capture_output=True, text=True,
                            check=True, timeout=180)
    if result.stdout != expected:
        raise AssertionError(f"{args}\nexpected:\n{expected}actual:\n{result.stdout}")


def bundle(payload):
    value = 0
    for byte in payload.encode("ascii"):
        value = (31 * value + byte) % MOD
    return (payload + f"check {value}\n").encode("ascii")


def transfer(binary, root):
    src = root / "origin"
    dst = root / "remote"
    src.mkdir()
    dst.mkdir()
    script = root / "transfer"

    def run(directory, text):
        commands, expected = transcript(text)
        script.write_text(commands)
        check(binary, ["script", script, directory], expected)

    run(src, """
    write y z
    stage *
    commit start => commit 1
    branch side 1
    write b a
    stage *
    commit left => commit 2
    switch side
    write c z
    stage *
    commit right => commit 3
    merge main both => merge 4
    write hidden unpublished
    export HEAD send => bundle commits=4 blobs=2 files=8
    bundle send => bundle commits=4 blobs=2 files=8
    export 0 empty => bundle commits=0 blobs=0 files=0
    export 0 ../outside => error name
    """)
    payload = """REVISION 1
blobs 2
blob 1 a
blob 2 z
commits 4
commit 1 0 -1 start 1
file y 2
commit 2 1 -1 left 2
file b 1
file y 2
commit 3 1 -1 right 2
file c 2
file y 2
commit 4 3 2 both 3
file b 1
file c 2
file y 2
tip 4
"""
    assert (src / "send.bundle").read_bytes() == bundle(payload)
    assert (src / "empty.bundle").read_bytes() == bundle("REVISION 1\nblobs 0\ncommits 0\ntip 0\n")
    path = dst / "receive.bundle"
    path.write_bytes(bundle(payload))
    run(dst, """
    write w local
    stage *
    commit here => commit 1
    write temp z
    import receive remote => import 5 commits=4 blobs=1
    status => main@1 staged=0 dirty=1 conflicts=0
    import receive again => import 5 commits=0 blobs=0
    import receive again => error exists
    history remote c => 4
    cat remote b => a
    inspect remote => 5 both parents=4,3 files=1 added=1 removed=0
    bundle nonexistent => error missing
    verify => ok blobs=3 commits=5 branches=3 tags=0
    """)
    for old, new in [
        ("tip 4", "tip 3"), ("file y 2", "file y 3"),
        ("file c 2", "file y 2"), ("blob 1 a", "blob 1 z"),
        ("commit 2 1", "commit 2 2"), ("4 3 2 both", "4 3 1 both"),
        ("blobs 2", "blobs 4"), ("file b 1", "file ../b 1"),
        ("tip 4", "tip 4\nextra"), ("blob 2 z", "blob 2 a"),
    ]:
        path.write_bytes(bundle(payload.replace(old, new)))
        run(dst, """
        bundle receive => error corrupt
        import receive damaged => error corrupt
        verify => ok blobs=3 commits=5 branches=3 tags=0
        """)
    path.write_bytes(bundle(payload)[:-2])
    run(dst, "bundle receive => error corrupt")


def test(binary):
    with tempfile.TemporaryDirectory() as root:
        transfer(binary, Path(root))
        script = Path(root) / "commands"
        for i, session in enumerate(sessions()):
            directory = Path(root) / str(i)
            directory.mkdir()
            for part in session:
                commands, expected = transcript(part)
                script.write_text(commands)
                check(binary, ["script", script, directory], expected)
            pack = directory / "store.pack"
            data = pack.read_bytes()
            script.write_text("verify\n")
            middle = len(data) // 2
            for corrupt in [data[:-3], data[:middle] + b"!" + data[middle+1:]]:
                if corrupt == data:
                    corrupt = data[:middle] + b"?" + data[middle+1:]
                pack.write_bytes(corrupt)
                check(binary, ["script", script, directory], "error corrupt\n")
                assert pack.read_bytes() == corrupt
        for n in (1, 2, 16, 17, 37, 101):
            directory = Path(root) / f"run{n}"
            directory.mkdir()
            check(binary, [str(n), directory], benchmark(n) + "\n")
            script.write_text("verify\n")
            check(binary, ["script", script, directory],
                  f"ok blobs={16+3*n} commits={1+3*n} branches=1 tags=0\n")
    print(f"{binary} passed")


if __name__ == "__main__":
    if len(sys.argv) == 1:
        raise SystemExit("usage: run_tests.py <binary> ...")
    for path in sys.argv[1:]:
        test(path)
