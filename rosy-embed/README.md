# rosy-embed

Run [Rosy](https://github.com/rosy-team/rosy) programs, including COSY INFINITY
`.fox` sources, inside a Rust program. One dependency:

```toml
[dependencies]
rosy-embed = "1.19"
```

```rust
use rosy_embed::rosy;

// A program's printed (unit 6) output:
let out: String = rosy!(r#"
    BEGIN; VARIABLE (RE) X; X := 2; WRITE 6 X*3; END;
"#);
assert_eq!(out.trim(), "6.000000000000000");

// Rust values in and out of its top-level variables:
let (y, v): (f64, Vec<f64>) = rosy!(in X = 2.0, out Y, out V, r#"
    BEGIN; VARIABLE (RE) X; VARIABLE (RE) Y; VARIABLE (VE) V;
    Y := X*3; V := X & Y; END;
"#);
assert_eq!((y, v), (6.0, vec![2.0, 6.0]));

// A file, relative to your crate's Cargo.toml (`.fox` reads as COSY):
// let out = rosy_embed::include_rosy!("physics/lattice.fox");
```

The program is transpiled when your crate compiles, so a Rosy error is a
compile error at the macro, and it runs in-process when the expression is
evaluated. The options (`cosy`, `dynamic`), how values convert, and what's
not supported yet are in the
[`rosy!` documentation](https://docs.rs/rosy-embed/latest/rosy_embed/macro.rosy.html).

Not supported yet: programs that need a real MPI build (the particle store)
or `EXTERN` kernels are refused at compile time, and runs are serialized
process-wide because the runtime has global state.

`rosy-embed` re-exports `rosy-macros` and `rosy-lib` at matching versions;
depend on it rather than on those two directly.
