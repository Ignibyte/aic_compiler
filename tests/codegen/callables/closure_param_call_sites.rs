//! Purpose:
//! Integration tests for a user function's callable parameter bound to callables of different
//! shapes at different call sites. The checker kept one signature per parameter, the last site's,
//! and the callee called every argument through it: an object read back through another
//! closure's `int` return, and `strtoupper` through `strlen`'s.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout.
//! - Expected values are real `php` 8.5 output for the same fixture.

use crate::support::*;

/// Call sites that disagree on the callable's return or parameters each get their own result;
/// sites that agree, and one site reached twice, keep the static signature.
#[test]
fn test_callable_param_sites_with_different_shapes() {
    let out = compile_and_run(
        r#"<?php
class Html {}
function describe(\Closure $provider): string { $value = $provider(); return is_object($value) ? get_class($value) : gettype($value); }
echo describe(fn () => new Html()), '|', describe(fn () => 3), '|', describe(fn () => 'x'), "\n";
function twice(\Closure $f, int $x): string { return gettype($f($x)) . ':' . var_export($f($x), true); }
echo twice(fn (int $a) => $a + 1, 1), '|', twice(fn (int $a) => "s$a", 2), '|', twice(fn (int $a) => $a / 4, 2), "\n";
function apply(callable $f, string $s): string { return gettype($f($s)); }
echo apply('strtoupper', 'a'), '|', apply('strlen', 'a'), "\n";
function same(\Closure $f): int { return $f() * 2; }
echo same(fn () => 1), '|', same(fn () => 20), "\n";
function once(\Closure $f): string { return $f(); }
for ($i = 0; $i < 2; $i++) { echo once(fn () => "r$i"), '|'; }
echo "\n";
"#,
    );
    assert_eq!(
        out,
        "Html|integer|string\ninteger:2|string:'s2'|double:0.5\nstring|integer\n2|40\nr0|r1|\n"
    );
}
