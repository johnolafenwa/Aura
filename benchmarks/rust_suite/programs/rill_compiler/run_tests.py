"""Exercise the compiler with source programs and a direct business-rule model."""
from pathlib import Path
import subprocess
import sys
import tempfile


def benchmark(count):
    total = digest = 0
    for index in range(count):
        unit = 9 + (37 * index + 11) % 89
        rate = 5 + (13 * index + 7) % 71
        for trial in range(32):
            units = 1 + (index * 47 + trial * 19) % 120
            loyal = (index + trial) % 3 == 0
            price = unit * units + sum(
                (units + j * rate) % 17
                for j in (1, 2, 3, 4)
                if loyal or j != 2
            )
            if loyal or units >= 80:
                price -= price * min(rate, 30) // 100
            else:
                price += max(1, unit // 5)
            value = min(price, 50000)
            total += value
            digest = (131 * digest + value) % 1000000007
    return (f"rill_compiler functions={count + 1} parameters={2 * count + 2} "
            f"locals={3 * count} calls={32 * count} total={total} checksum={digest}")


def cases():
    yield "lint", """
        fn f(x:int, y:int)->int {
            var z:int=1;
            var w:int=y;
            z = 3;
            {let x:int=x; print x;}
            return 1;
            if true {print 7;}else{return 2;}
        }
    """, "f unused=2 readonly=1 shadow=1 dead=3 complexity=2 output=true trap=false loops=false"
    yield "lint", """
        fn a()->int{return b();}
        fn b()->int{assert false;return c();}
        fn c()->int{print b();return 0;}
        fn d()->int{return 1;}
    """, """a unused=0 readonly=0 shadow=0 dead=0 complexity=1 output=true trap=true loops=true
b unused=0 readonly=0 shadow=0 dead=0 complexity=1 output=true trap=true loops=true
c unused=0 readonly=0 shadow=0 dead=0 complexity=1 output=true trap=true loops=true
d unused=0 readonly=0 shadow=0 dead=0 complexity=1 output=false trap=false loops=false"""
    yield "lint", """
        fn f(flag:bool)->int {
            var x:int=3;
            while flag && (flag || false) {
                if flag {break;}else{continue;}
                x %= 2;
            }
            return flag?1:2;
        }
    """, "f unused=0 readonly=0 shadow=0 dead=1 complexity=6 output=false trap=true loops=true"
    yield "lint", """
        fn k()->int {return pow(2,2);}
        fn m()->int {return 7/2;}
        fn n()->int {return 3%2;}
    """, "\n".join(f"{name} unused=0 readonly=0 shadow=0 dead=0 complexity=1 output=false trap=true loops=false" for name in "kmn")
    many = "".join(f"let n{i}:int={i};" for i in range(48))
    total = "+".join(f"n{i}" for i in range(48))
    yield "run", "fn main()->int{" + many + "return " + total + ";}", "return 1128"
    yield "run", "fn main()->int{return -1000000000*1000000000;}", "return -1000000000000000000"
    yield "run", "fn main()->int{print false && fail(); return true?3:4/0;}fn fail()->bool{assert false;return true;}", "false\nreturn 3"
    yield "format", """fn f(a:int,b:bool)->int{var x:int=0x10;if b{
    x+=-a*2;}else{x=0;}return b?x:abs(a);}fn main()->int{return f(3,true);}""", """fn f(a: int, b: bool) -> int {
    var x: int = 16;
    if b {
        x += ((-a) * 2);
    } else {
        x = 0;
    }
    return (b ? x : abs(a));
}

fn main() -> int {
    return f(3, true);
}"""
    yield "format", "fn main()->int{while true{break;}assert !false;return 0b10;}", """fn main() -> int {
    while true {
        break;
    }
    assert (!false);
    return 2;
}"""
    yield "calls", """
        fn a()->int{return b()+b();}
        fn b()->int{return false?a():abs(c());}
        fn c()->int{return 0;}
        fn main()->int{print a();return c();}
    """, """a direct=1 reachable=3 recursive=true
b direct=2 reachable=3 recursive=true
c direct=0 reachable=0 recursive=false
main direct=2 reachable=3 recursive=false"""
    yield "calls", "fn f()->bool{return true||f();}", "f direct=1 reachable=1 recursive=true"
    # Each case supplies input independently of the compiler's generator.
    yield "check", "fn f(x:int)->int {let y:int=x;return y;}", "ok functions=1 parameters=1 locals=1"
    yield "run", """
        fn main()->int { return fact(6); }
        fn fact(x:int)->int {
            if x==0 {return 1;} else {return x*fact(x-1);}
        }
    """, "return 720"
    yield "run", """
        fn mark(x:int)->int { print x; return x; }
        fn main()->bool {
            print true || mark(9) == 9;
            print false && 1/0 == 3;
            print max(mark(3),mark(5));
            return false ? mark(1) == 1 : even(4);
        }
    """, "true\nfalse\n3\n5\n5\nreturn true"
    yield "run", """
        fn main()->int {
            var a:int=0;
            var sum:int=0;
            while a < 6 {
                a+=1;
                if a==2 {continue;}
                var b:int=0;
                while true {
                    b+=1;
                    if b>2 {break;}
                    sum+=a*b;
                }
            }
            return sum;
        }
    """, "return 57"
    yield "eval 12 true", """
        fn calc(a:int,flag:bool)->int {
            {let a:int=a+7;print a;}
            return flag ? a : 0;
        }
    """, "19\nreturn 12"
    yield "run", """
        /* forms */ fn main()->int {
            print 0xAf + 0b1_010 + 1_000; // 1185
            print -17 / 5;
            print -17 % 5;
            print 17 / -5;
            print 17 % -5;
            print 9-4-2;
            return false ? 7 : true ? 8 : 9;
        }
    """, "1185\n-3\n-2\n-3\n2\n3\nreturn 8"
    yield "run", """
        fn main()->int {
            var x:int = 17;
            x *= 2;
            x /= 3;
            x %= 4;
            x -= 10;
            print x;
            x = 3;
            assert (x>=3 && x<=3) && !(x<2 || x>4);
            return x;
        }
    """, "-7\nreturn 3"
    yield "run", """
        fn main()->int {
            print gcd(-45,30);
            print gcd(0,0);
            print sign(-6)+sign(2)+sign(0);
            print pow(0,0);
            print clamp(7,1,5);
            print even(-2);
            print number(false);
            return abs(-3)*pow(2,4);
        }
    """, "15\n0\n0\n1\n5\ntrue\n0\nreturn 48"
    yield "run", "fn main()->int{return main();}", "error depth"
    yield "run", "fn f()->int{return 1;}", "error unknown"
    yield "run", "fn main(a:bool)->bool{return a;}", "error arity"
    yield "run", "fn main()->int{return 0;}/*", "error lex"
    yield "run", "fn main()->int{return 0;}fn main()->int{return 1;}", "error duplicate"
    yield "run", "fn gcd()->int{return 3;}", "error duplicate"
    yield "check", "fn f(a:int)->int{a=0;return a;}", "error immutable"
    yield "check", "fn f(a:int,a:bool)->int{return 0;}", "error duplicate"
    yield "check", "fn f()->int{if true{return 1;}}", "error return"
    yield "check", "fn f()->bool{return true;}fn g()->int{return f();}", "error type"
    yield "run", "fn main()->int{print 4;assert false;return 2;}", "4\nerror assertion"
    for kind, statements in {
        "lex": ["return 0b2;", "return 0x;", "return 1__1;", "return 1000000001;", "return @;"],
        "syntax": ["return 3", "let x=4;return x;", "return (1+);", "return ;"],
        "type": ["return true;", "return 2+true;", "if 1 {}return 0;",
                 "return true ? 1 : false;", "return number(1);", "return +true;",
                 "assert 5;return 0;", "return 1;print 1==true;"],
        "zero": ["return 1/0;", "return 3%0;"],
        "loop": ["break;return 1;", "continue;return 1;"],
        "arity": ["return max(1);", "return min(1,2,3);"],
        "unknown": ["return missing();", "return unknown;", "return true?1:missing;",
                    "{var n:int=1;}return n;"],
        "duplicate": ["let a:int=1;var a:int=2;return a;"],
        "immutable": ["let a:int=1;a+=2;return a;"],
        "domain": ["return pow(2,-1);", "return pow(1,31);"],
    }.items():
        for body in statements:
            yield "run", f"fn main()->int{{{body}}}", f"error {kind}"


def check(binary, args, expected):
    output = subprocess.check_output([binary, *args], text=True, timeout=60)
    if output != expected + "\n":
        raise AssertionError(f"{args}: {output!r} != {expected!r}")


def main():
    if not sys.argv[1:]:
        raise SystemExit("usage: run_tests.py <binary> ...")
    for binary in sys.argv[1:]:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "source.rill"
            for mode, source, expected in cases():
                path.write_text(source)
                command, *args = mode.split()
                if command == "eval":
                    args.insert(0, "calc")
                try:
                    check(binary, [command, path, *args], expected)
                except Exception:
                    print(source, file=sys.stderr)
                    raise
            for count in [1, 2, 13, 79, 101]:
                check(binary, [str(count)], benchmark(count))
        print(f"{binary} passed")


if __name__ == "__main__":
    main()
