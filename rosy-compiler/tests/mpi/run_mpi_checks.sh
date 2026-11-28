#!/usr/bin/env bash
# PLOOP/ENDPLOOP on several MPI ranks, against Intel COSY 10.2.
#
# The construct suite runs one process only (`rosy test`), and the in-process
# rosy! suite skips MPI programs. This script builds each program with Rosy,
# runs it on 1-4 ranks with mpirun, and compares the printed lines (sorted,
# blanks trimmed and collapsed, since ranks interleave and COSY pads reals)
# with what Intel COSY 10.2 printed for the same program on the same number
# of ranks (`<name>.np<N>.expect`, from Metis job 270703, Nov 27 2026).
#
#   ploop_function   PLOOP, PNPRO and PROOT inside FUNCTIONs
#   ploop_formal     ENDPLOOP into procedure arguments: 1-D, 2-D, 3-D,
#                    through a second procedure, option 2, a single value
#   ploop_single     ENDPLOOP of a single-value argument, one group
#   ploop_single_groups  the same, one group per rank
#   endploop_opt1..8  each ENDPLOOP communication option for every way of
#                    splitting the ranks into groups, from one PLOOP statement;
#                    options 1-4 against COSY's output (job 270860), options
#                    5-8 against a model of COSY's code, because COSY 10.2
#                    crashes in options 5-6 and aliases array elements in 7-8
#                    (see each program's header; rosy-team/rosy#123)
# (rosy-team/rosy#123 finding 43). The first two are the construct cases of
# the same name; their programs are read from there.
#
# Usage: rosy-compiler/tests/mpi/run_mpi_checks.sh [path/to/rosy]
# Needs mpirun (Open MPI). Builds into target/mpi-checks (kept, so a second
# run only recompiles the programs).
set -u -o pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
rosy=${1:-$root/target/release/rosy}
work=$root/target/mpi-checks
mkdir -p "$work"

norm() {
    sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' -e 's/[[:space:]][[:space:]]*/ /g' \
        | grep -v '^$' | LC_ALL=C sort
}

passed=0
failed=0
for first in "$here"/*.np1.expect; do
    name=$(basename "$first" .np1.expect)
    if [ -f "$here/$name.fox" ]; then
        cp "$here/$name.fox" "$work/$name.fox"
    else
        sed '/^======= /,$d' "$here/../constructs/statements/core/$name.fox" > "$work/$name.fox"
    fi
    if ! (cd "$work" && "$rosy" build -r -d "$work/out" -o "$name.bin" "$name.fox") \
        > "$work/$name.build.log" 2>&1; then
        echo "FAIL $name: build failed (see $work/$name.build.log)"
        failed=$((failed + 1))
        continue
    fi
    for np in 1 2 3 4; do
        expect="$here/$name.np$np.expect"
        [ -f "$expect" ] || continue
        got="$work/$name.np$np.got"
        if ! mpirun --oversubscribe -np "$np" "$work/$name.bin" 2> "$work/$name.np$np.err" \
            | norm > "$got"; then
            echo "FAIL $name np=$np: the program failed (see $work/$name.np$np.err)"
            failed=$((failed + 1))
        elif diff -u "$expect" "$got" > "$work/$name.np$np.diff"; then
            echo "ok   $name np=$np"
            passed=$((passed + 1))
        else
            echo "FAIL $name np=$np: differs from the expected output:"
            head -20 "$work/$name.np$np.diff"
            failed=$((failed + 1))
        fi
    done
done
echo "$passed passed, $failed failed"
[ "$failed" = 0 ]
