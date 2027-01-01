"""Known answers and independent courier arithmetic for DeskScript."""

from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from textwrap import dedent

ROOT = Path(__file__).resolve().parent


def delivery(number, seed):
    """A direct Python schedule, independent of the interpreter."""
    state = seed

    def choose(size):
        nonlocal state
        state = (48271 * state + 11) % 2147483647
        return state % size

    jobs = []
    for i in range(16):
        district = ["east", "west", "hill", "dock", "north"][choose(5)]
        distance = choose(25) + 1
        units = choose(8) + 1
        urgent = choose(5) < 2
        gross = 3 * distance + 4 * units + 15 * urgent
        fee = gross - gross * (number % 17) // 100
        jobs.append((not urgent, -units, i, district, distance, fee))
    clocks = [0] * 4
    speeds = [8 + (seed + i * 7) % 9 for i in range(4)]
    fees = {}
    trace = number
    for _, negative, i, district, distance, fee in sorted(jobs):
        ends = [clock + distance * 24 // speed for speed, clock in zip(speeds, clocks)]
        rider = ends.index(min(ends))
        clocks[rider] = ends[rider] - negative
        fees[district] = fees.get(district, 0) + fee
        trace = (trace * 131 + rider * 31 + i) % 1000000007
    for district, cost in fees.items():
        trace = (trace * 131 + cost * len(district)) % 1000000007
    urgent = sum(not job[0] for job in jobs)
    return sum(fees.values()), 16 + 2 * urgent, max(clocks), urgent, trace


def benchmark(count):
    seed = 73
    totals = [0] * 4
    code = 17
    for n in range(1, count + 1):
        seed = seed * 48271 % 2147483647
        result = delivery(n, seed)
        for i in range(4):
            totals[i] += result[i]
        for x in result:
            code = (code * 65599 + x) % 1000000007
    return (f"script_interpreter rounds={count} fees={totals[0]} tips={totals[1]} "
            f"minutes={totals[2]} rush={totals[3]} checksum={code}")


CASES = {
    "literals": (r"""
        // Comments and escapes
        let x; /* a
        block */
        print(x, null, true, false, 0x20, 012, 'a\x42c', "\"hi\"");
        print(round, seed, this, typeof missing, typeof null, typeof []);
        print(1 + 2 * 3 ** 2, 2 ** 3 ** 2, -13 / 5, -13 % 5);
        print((7 & 6) ^ 3, 1 << 5, -8 >> 2, ~2, 3 | 8);
        print(!0, '9' + 2, '12' < '5', true == '1', 0 === false, null == undefined);
    """, 'undefined null true false 32 12 aBc "hi"\n1 73 undefined undefined object object\n19 512 -2 -3\n5 32 -2 -3 11\ntrue 92 true true false true'),
    "assign": ("""
        let n = 0;
        function once() { return n++; }
        let a = [10,20];
        a[once()] += 3;
        print(a, n, ++n, n--, n);
        let x = 3;
        x *= 5; x -= 2; x %= 9; x **= 2; x /= 3;
        x |= 8; x &= 14; x ^= 3; x <<= 2; x >>= 1;
        print(x, false && once(), true || once(), 0 ?? 8, null ?? 5, n);
        print(0 ? 1 : 2 ? 'yes' : 'no', void (a[0] = 2), a);
    """, "13,20 1 2 2 1\n30 false true 0 5 1\nyes undefined 2,20"),
    "scopes": ("""
        let n = 1;
        function counter(start) {
            let n = start;
            return function(step) { n += step; return n; };
        }
        let a = counter(7);
        let b = counter(4);
        { let n = 11; print(a(n), b(3)); }
        print(n, a(2), b(-1), typeof a);
        function fib(x) { if (x < 2) return x; return fib(x-1) + fib(x-2); }
        function args(a,b) { print(a,b); }
        print(fib(10), args(1));
        let functions = [];
        for (const k of [7,8,9]) functions.push(function() { return k; });
        print(functions[0](), functions[2]());
    """, "18 7\n1 20 6 function\n1 undefined\n55 undefined\n7 9"),
    "control": ("""
        let i = 0; let log = "";
        do { i++; if (i === 2) continue; log += i; } while (i < 3);
        while (i < 10) { i++; if (i === 5) break; }
        for (let j = 0; j < 6; j++) {
            switch (j) {
                case 0: log += "a";
                case 1: log += "b"; break;
                default: log += "c"; continue;
                case 5: break;
            }
            log += ".";
        }
        print(i, log);
        for (;;) { break; }
        let a = [1,2,3];
        for (let x of a) { a.push(x*2); }
        print(a);
    ""","5 13ab.b.ccc.\n1,2,3,2,4,6"),
    "objects": ("""
        let root = {base:7, get:function() { return this.x + this.base; }};
        let obj = Object.create(root);
        obj.x = 9;
        print(obj.get(), 'base' in obj, Object.hasOwn(obj,'base'));
        obj.base = 5;
        print(obj.get(), Object.keys(obj), Object.getPrototypeOf(obj) === root);
        print(delete obj.base, obj.get(), Object.keys(obj));
        let key = '1';
        let a = {x:1, y:2, [key+'a']:3, x:4};
        delete a.x; a.x = 9;
        let b = Object.assign({},a,{y:8});
        print(Object.keys(b), Object.values(b), b === a);
        let copy = Object.fromEntries(Object.entries(b));
        for (let k in copy) print(k,copy[k]);
        print('length' in [0], Object.keys('hey'), Object.values('abc'));
    ""","16 true false\n14 x,base true\ntrue 16 x\ny,1a,x 8,3,9 false\ny 8\n1a 3\nx 9\ntrue 0,1,2 a,b,c"),
    "arrays": ("""
        let a = Array.of(3,1,2);
        print(a.push(9,7), a.unshift(4,5), a.shift(), a.pop());
        print(a.splice(-2,1,8,6), a.join(':'));
        print(a.slice(1,-2), a.at(-1), a.indexOf(8), a.includes('8'));
        print(a.fill(7,1,3).reverse(), a.concat([0,1],2));
        a.length = 2; a[4] = 10;
        delete a[0];
        print(a.length, a.join('/'), Array.isArray(a), Array.from('abc'));
        print([1,[2,[3,[4]]]].flat(2).length, [10,2,1].sort());
        let z = [{n:2,k:'a'},{n:1,k:'b'},{n:2,k:'c'}];
        z.sort(function(a,b){return a.n-b.n;});
        print(z.map(function(o){return o.k;}).join(''));
    ""","5 7 4 7\n2 5:3:1:8:6:9\n3,1,8 9 3 false\n9,6,8,7,7,5 9,6,8,7,7,5,0,1,2\n5 /6///10 true a,b,c\n4 1,10,2\nbac"),
    "callbacks": ("""
        let values = [3,6,7,8];
        function even(n){return n%2 === 0;}
        print(values.some(even), values.every(even), values.find(even), values.findIndex(even));
        print(values.filter(even).map(function(n,i){return n+i;}));
        print(values.reduce(function(a,b){return a+b;}));
        print(values.reduceRight(function(a,b){return a+'-'+b;},'x'));
        let trace = '';
        values.forEach(function(v,i,a){ trace += v; a.push(i); });
        print(trace, values);
        print([].some(even), [].every(even), [].find(even), [].findIndex(even));
    ""","true false 6 1\n6,9\n24\nx-8-7-6-3\n3678 3,6,7,8,0,1,2,3\nfalse true undefined -1"),
    "strings": ("""
        let s = 'abcba';
        print(s.length, s.charAt(1), s.at(-1), s.charCodeAt(2), s.charCodeAt(7));
        print(s.slice(-3,-1), s.substring(3,1), s.indexOf('b',2), s.includes('cb'));
        print(s.startsWith('bc',1), s.endsWith('ba'), s.indexOf(''));
        print('  HELLO '.trim().toLowerCase(), 'hi'.toUpperCase(), 'x'.repeat(3));
        print('a--b-'.split('-').join('|'), 'foo'.split('').reverse().join(''));
        print('x'.padStart(6,'ab'), 'xy'.padEnd(5,'!'));
        print(s.replace('b','X'), s.replaceAll('b','-'), s.concat('!', 4));
        print(' a '.trimStart()+'!', '!'+ ' a '.trimEnd());
    ""","5 b a 99 -1\ncb bc 3 true\ntrue true 0\nhello HI xxx\na||b| oof\nababax xy!!!\naXcba a-c-a abcba!4\na ! ! a"),
    "numbers": ("""
        print(Math.abs(-7), Math.sign(-3), Math.pow(4,3), Math.sqrt(110));
        print(Math.min(7,0,-2),Math.max(7,3,4));
        print(Number(' -7 '),Number(true), Boolean(''), Boolean([]), String([null,1]));
        print(parseInt('ff',16), parseInt('-12',3), String.fromCharCode(65,90));
    ""","7 -1 64 10\n-2 7\n-7 1 false true ,1\n255 -5 AZ"),
    "exceptions": ("""
        function decide(x) {
            try { if (x) return 123; throw {why:7}; }
            catch (e) { return e.why; }
            finally { print('release'); }
        }
        print(decide(true), decide(false));
        function override() { try { throw 99; } finally {return 'ok';} }
        print(override());
        for (let i = 0; i<3; i++) {
            try { if (i===0) continue; break; } finally {print(i);}
        }
        try { print(3/0); } catch(e) { print('caught',e); }
        throw 'halt';
    ""","release\nrelease\n123 7\nok\n0\n1\ncaught zero\nthrow halt"),
    "json": (r"""
        let tree = JSON.parse(' {"a":[-2,true,null,"\\u0041"],"b":1,"b":2} ');
        print(tree.a[3],tree.b,Object.keys(tree));
        tree.c = undefined; tree.d = function(){};
        tree.a.push(undefined);
        print(JSON.stringify(tree));
        print(JSON.stringify({s:'x\n"\t',z:['ok',false]}));
        let q = {}; q.q = q;
        try { JSON.stringify(q); } catch (e) {print(e);}
        let shared = {x:1};
        print(JSON.stringify([shared,shared]));
    """, 'A 2 a,b\n{"a":[-2,true,null,"A",null],"b":2}\n{"s":"x\\n\\"\\t","z":["ok",false]}\ncycle\n[{"x":1},{"x":1}]'),
}

CASES.update({
    "optional": ("""
        let hits = 0;
        let entry = {name:"north", inner:{n:4}};
        print(entry?.name, entry?.inner?.n, entry.missing?.n);
        print(null?.[hits++],undefined?.z,hits);
        print(entry?.['name'],entry?.missing ?? 'none');
    """, "north 4 undefined\nundefined undefined 0\nnorth none"),
    "spread": ("""
        let a = [1,2];
        let b = [0,...a,3,...'xy'];
        a[0] = 7;
        print(...b);
        let c = {x:1, ...{y:3,x:4}, z:5, ...'ab'};
        print(Object.keys(c), Object.values(c));
        print(Math.max(...a,8,...[5,6]));
    """, "0 1 2 3 x y\nx,y,z,0,1 4,3,5,a,b\n8"),
    "map": ("""
        let key = {};
        let m = Map([[1,'number'],['1','text'],[key,'old']]);
        print(m.set(key,'new') === m,m.size,m.get(1),m.get('1'));
        print(m.has({}),m.has(key),m.get({}),m.delete('1'),m.delete('1'));
        m.set('1','last');
        print(m.values(),m.keys());
        for (const pair of m) print(pair.join('='));
        print(Array.from(m).length,typeof m,String(m),JSON.stringify(m));
        m.forEach(function(v,k,map) {print(v,map===m); map.clear();});
        print(m.size);
    """, "true 3 number text\nfalse true undefined true false\nnumber,new,last 1,[object Object],1\n1=number\n[object Object]=new\n1=last\n3 object [object Map] {}\nnumber true\nnew true\nlast true\n0"),
    "set": ("""
        let s = Set('abracadabra');
        print(s.size,s.keys(),s.values(),s.has('r'));
        print(s.delete('b'),s.add('b') === s,s.add('b').size);
        print([...s],s.entries()[1]);
        let seen = '';
        s.forEach(function(v,k,set) { seen += v+k; set.add('x'); });
        print(seen,s.values());
        print(s.clear(),s.size,String(s));
    """, "5 a,b,r,c,d a,b,r,c,d true\ntrue true 5\na,r,c,d,b r,r\naarrccddbb a,r,c,d,b,x\nundefined 0 [object Set]"),
})


CASES.update({
    "transforms": ("""
        let a=[3,2,3,1];
        print(a.toReversed(), a.toSorted(), a.with(-1,7), a);
        print(a.toSpliced(1,2,5,6,7),a.lastIndexOf(3),a.lastIndexOf(3,-3));
        function odd(x){return x%2;}
        print(a.findLast(odd),a.findLastIndex(odd),a.findLastIndex(function(){return false;}));
        print(a.flatMap(function(x){return odd(x)?[x,x]:x;}));
        print(JSON.stringify(a.groupBy(odd)));
        print(JSON.stringify(Object.groupBy("see",function(x){return x;})));
    """, '1,3,2,3 1,2,3,3 3,2,3,7 3,2,3,1\n3,5,6,7,1 2 0\n1 3 -1\n3,3,2,3,3,1,1\n{"1":[3,3,1],"0":[2]}\n{"s":["s"],"e":["e","e"]}'),
    "relations": ("""
        let a=Set([4,3,2]); let b=Set([3,2,1]);
        print(a.union(b).values(),a.intersection(b).values());
        print(a.difference(b).values(),a.symmetricDifference(b).values());
        print(a.isSubsetOf(b),a.isSupersetOf(Set([3])),a.isDisjointFrom(Set([1])));
        print(a.values(),b.values());
    ""","4,3,2,1 3,2\n4 4,1\nfalse true true\n4,3,2 3,2,1"),
    "formatting": ("""
        print((-255).toString(16),(31).toString(2),(0).toString(),(35).toString(36));
        print((4).toFixed(),(-8).toFixed(3),(0).toFixed(2));
        print('ababa'.lastIndexOf('ba'),'ababa'.lastIndexOf('ba',2),'b'.localeCompare('aa'));
        let trace = '';
        function change(m,i,s){ trace += i; return m.toUpperCase()+s.length; }
        print('ababa'.replaceAll('a',change),trace,'ababa'.replace('a',change),trace);
    ""","-ff 11111 0 z\n4 -8.000 0.00\n3 1 1\nA5bA5bA5 024 A5baba 0240"),
})


CASES.update({
    "patterns": (r"""
        let word = RegExp("[a-z]+\\d?", "i");
        print(word.source,word.flags,word,typeof word,word===RegExp(word.source,word.flags));
        print(JSON.stringify(word.exec("42Go3!")),word.exec("404"));
        print(word.findAll("Abc12 dEf7 + ab").join('/'));
        let field = RegExp("^\\w+\\s*=\\s*[^,]+$");
        print(field.test("foo2 = hi"),field.test("x,y=2"),field.test("q="));
        print(RegExp("a*aab").test("aaab"), RegExp("a.*c").exec("abcac").end);
        print(JSON.stringify(RegExp("b*").findAll("abbc")));
        print(JSON.stringify(RegExp("$").exec("abc")));
        print(RegExp("[^a-c]+","i").findAll("xByCZ"));
        print(RegExp("[\\d\\-]+").findAll("x14-7b"));
        print(RegExp("\\S+").findAll("a\\tb c"),RegExp("a.b").test("a\nb"));
    """, r"""[a-z]+\d? i /[a-z]+\d?/i object false
{"match":"Go3","index":2,"end":5} null
Abc1/dEf7/ab
true false false
true 5
["","bb","",""]
{"match":"","index":3,"end":3}
x,y,Z
14-7
a\tb,c false"""),
})


ERRORS = {
    "pattern": ['RegExp("x","g");', 'RegExp("a**");', 'RegExp("[z-a]");',
                'RegExp("b(");', 'RegExp("[]");', 'RegExp("[a");',
                'RegExp("x^");', 'RegExp("+");', 'RegExp("[a-]");'],
    "syntax": [
        "print('never'); let n = ;", "const x;", "/*", "print(0x);",
        "function f(a,a){}", "1 = 3;", "if (true) {", "let y = 12a;",
        "let t={}; t?.x=1;", "let x=...f;", "try {}", "let a = [1,,2];", "print('bad\\q');", "let x = 1",
    ],
    "name": ["print(nope);", "absent = 2;"],
    "constant": ["const v=2;v++;"],
    "duplicate": ["let v; let v;"],
    "control": ["break;", "continue;", "return;"],
    "range": ["print(1<<63);", "let x=[];x.length=-2;", "Math.sqrt(-1);", "[1].with(2,7);", "(1).toFixed(22);", "(4).toString(1);", "'a'.repeat(-1);"],
    "type": ["null.x;", "let n=1;n();", "for(let k of {}){}", "Number(undefined);", "Map([[1]]);", "Set(7);", "Set().union([7]);", "print(...true);"],
    "arity": ["Math.abs();", "[1].map();"],
    "empty": ["[].reduce(function(a,b){return a+b;});"],
    "number": ["parseInt('q',8);", "Number('1.2');"],
    "zero": ["1%0;"],
    "depth": ["function loop(){return loop();}loop();"],
    "json": [f"JSON.parse('{bad}');" for bad in ('[1,]', '1.0', '01', '{}x','{"x":') ],
}


def run(binary, *args):
    process = subprocess.run([binary, *args], capture_output=True, text=True, timeout=180)
    assert process.returncode == 0, (args, process.returncode, process.stderr)
    return process.stdout


def suite(binary):
    for n in (1, 3, 19):
        answer = benchmark(n) + "\n"
        observed = run(binary, str(n))
        assert observed == answer, (binary, n, observed, answer)
    with TemporaryDirectory() as tmp:
        source = Path(tmp) / "test.js"
        for name, (script, expected) in CASES.items():
            source.write_text(dedent(script))
            actual = run(binary, "script", source)
            assert actual == expected + "\n", (binary, name, actual, expected)
            print("pass", binary, name)
        for code, bad in ERRORS.items():
            for text in bad:
                source.write_text(text)
                actual = run(binary, "script", source)
                assert actual == f"error {code}\n", (binary, text, actual, code)
    expected = " ".join(map(str, delivery(1, 73))) + "\n"
    assert run(binary, "script", ROOT / "dispatch.js") == expected
    print("pass", binary, "errors and dispatch")


if __name__ == "__main__":
    if len(sys.argv) == 1:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for binary in sys.argv[1:]:
        suite(binary)
