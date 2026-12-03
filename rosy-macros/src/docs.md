```ignore
let out: String = rosy_embed::rosy!(r#"
    BEGIN;
        VARIABLE (RE) X;
        X := 2;
        WRITE 6 X*3;
    END;
"#);
assert_eq!(out.trim(), "6.000000000000000");

let out = rosy_embed::include_rosy!("tests/prog.fox");
```

The program is transpiled when the calling crate compiles (a Rosy error is
a compile error), runs in-process when the expression is evaluated, and the
expression's value is everything the program wrote to unit 6. A runtime
error, a panic or `QUIT n` with n ≠ 0 panics with the program's message and
partial output; `QUIT 0` ends the program normally.

Options go before the source, separated by commas:
- `cosy`: read the source as COSY syntax (`include_rosy!` also does this
  for `.fox` files);
- `dynamic`: type every variable `ANY`, the dynamic path (an oracle for
  type inference: the output must equal the typed build's).

## Passing values in and out

After the options, and before the source, a program's top-level
variables can be bound to Rust values:

- `in X = expr`: the program starts with `X` set to `expr`, converted with
  `Into` to the variable's type, right after its `VARIABLE` declaration;
- `out Y`: the macro evaluates to `Y`'s value at the end of the program;
- `inout Z = expr`: both.

```ignore
let (y, v): (f64, Vec<f64>) = rosy_embed::rosy!(in X = 2.0, out Y, out V, r#"
    BEGIN;
        VARIABLE (RE) X; VARIABLE (RE) Y; VARIABLE (VE) V;
        Y := X*3; V := X & Y;
    END;
"#);
assert_eq!((y, v), (6.0, vec![2.0, 6.0]));
```

With one `out` the macro evaluates to that value, with several to a tuple
in the order they are written, and with none to the program's unit-6
output as before. When there are outputs, what the program writes to unit
6 goes to standard output instead, as it would from a compiled program.

A bound variable must be declared, and used, at the top level of the
program: not inside a PROCEDURE, FUNCTION, LOOP or IF (a COSY program that
keeps everything inside `PROCEDURE RUN` can't bind it yet). Its Rust type
follows from its Rosy type: `RE` is `f64`, `ST` `String`, `LO` `bool`, `CM`
`Complex64`, `VE` `Vec<f64>`, `DA` and `CD` rosy-lib's types, arrays nest
`Vec`s, and an untyped (`dynamic`, or COSY array cell) value is a
`RosyValue`. Bind names that are valid Rust identifiers; an input
expression stops at the first top-level comma, so put one with a comma in
angle brackets (`HashMap::<K, V>::new()`) in parentheses. `QUIT 0` before
the end of a program with outputs panics, since there is nothing to
return.

`include_rosy!` takes a path relative to the calling crate's
`CARGO_MANIFEST_DIR`. Only the part before the first line starting with
`======= ` is the program, so construct-case files work unchanged. The
program runs with the file's folder as working directory.

Depend on the `rosy-embed` crate, which re-exports these macros together
with the matching `rosy-lib` they generate code against. (Depending on
`rosy-macros` and `rosy-lib` directly also works, at the same version.)
Runs are serialized
process-wide (`rosy_lib::output::run_captured`), because the runtime has
global state. PLOOP, PNPRO and PROOT run on the one-process stand-in, as
COSY runs them on one process. Programs that need a real MPI build (the
particle store) or EXTERN kernels are refused at compile time.

## Errors

A Rosy error found while transpiling is a compile error at the macro, one
per problem, each with the place it is at: for `rosy!` the line and column
in your `.rs` file (the source string's lines are counted as lines of that
file), for `include_rosy!` the line and column in the `.fox`/`.rosy` file:

```text
error: Rosy: Cannot apply Add to types '(RE)' and '(ST)'!
         --> src/main.rs:6:13: WRITE 6 X + 'oops';
```

The compiler underlines the whole string (or path): a proc macro can't
yet point inside a string literal on stable Rust, so the place is in the
message.

A run-time error, a panic, or `QUIT n` with n ≠ 0 panics with the place of
the statement it happened on, the reason, and what the program wrote to
unit 6 before it:

```text
Rosy program failed at src/main.rs:13:17: panicked: ARRAY INDEX OUT OF BOUND: index 7 of 'A', bound 3
```

Inside a PROCEDURE or FUNCTION that is the statement in its body; after one
returns, the caller's statement again. (Each statement of an embedded
program records its place before it runs, a single store; programs built
with the `rosy` CLI don't do this.)
