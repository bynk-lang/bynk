import { test } from "node:test";
import assert from "node:assert/strict";
import {
  __bynkIntAdd,
  __bynkIntAnd,
  __bynkIntAndNot,
  __bynkIntDiv,
  __bynkIntDivFloor,
  __bynkIntMod,
  __bynkIntMul,
  __bynkIntOr,
  __bynkIntPow,
  __bynkIntRem,
  __bynkIntShl,
  __bynkIntShr,
  __bynkIntSub,
  __bynkIntXor,
  __bynkRange,
  __bynkToInt,
} from "../src/int.ts";

test("#1657 __bynkIntDiv truncates toward zero and traps on zero", () => {
  assert.equal(__bynkIntDiv(7, 2), 3);
  assert.equal(__bynkIntDiv(-7, 2), -3);
  assert.throws(() => __bynkIntDiv(5, 0), /Int division by zero/);
  assert.throws(() => __bynkIntDiv(0, 0), /Int division by zero/);
});

test("#1657 __bynkToInt passes a safe integer and traps otherwise", () => {
  assert.equal(__bynkToInt(Math.round(2.5), "round"), 3);
  assert.throws(() => __bynkToInt(Math.round(Infinity), "round"), /Float.round: result is not a safe Int/);
  assert.throws(() => __bynkToInt(Math.floor(NaN), "floor"), /not a safe Int/);
  assert.throws(() => __bynkToInt(Math.trunc(1e300), "truncate"), /not a safe Int/);
});

// Standard-library K6b (#2598).
test("rem takes the dividend's sign and pairs with truncating /", () => {
  for (const [a, b] of [[7, 2], [-7, 2], [7, -2], [-7, -2], [6, 3], [-6, 3]]) {
    const r = __bynkIntRem(a, b);
    assert.equal(b * __bynkIntDiv(a, b) + r, a, `${a} rem ${b}`);
    assert.ok(r === 0 || Math.sign(r) === Math.sign(a), `${a} rem ${b} = ${r}`);
    assert.ok(!Object.is(r, -0));
  }
  assert.equal(__bynkIntRem(-7, 2), -1);
});

test("div floors and mod takes the divisor's sign, pairing with each other", () => {
  assert.equal(__bynkIntDivFloor(-7, 2), -4);
  assert.equal(__bynkIntMod(-7, 2), 1);
  assert.equal(__bynkIntMod(7, -2), -1);
  for (const [a, b] of [[7, 2], [-7, 2], [7, -2], [-7, -2], [6, 3], [-6, 3], [0, 5]]) {
    const d = __bynkIntDivFloor(a, b);
    const m = __bynkIntMod(a, b);
    assert.equal(b * d + m, a, `${a} div/mod ${b}`);
    assert.ok(!Object.is(m, -0));
  }
  for (let x = -20; x <= 20; x++) {
    const m = __bynkIntMod(x, 7);
    assert.ok(m >= 0 && m < 7, `${x} mod 7 = ${m}`);
  }
});

test("div, rem and mod fault on a zero divisor", () => {
  assert.throws(() => __bynkIntRem(1, 0), /Int\.rem: division by zero/);
  assert.throws(() => __bynkIntDivFloor(1, 0), /Int\.div: division by zero/);
  assert.throws(() => __bynkIntMod(1, 0), /Int\.mod: division by zero/);
});

test("pow is exact to the safe range and faults past it or on a negative exponent", () => {
  assert.equal(__bynkIntPow(0, 0), 1);
  assert.equal(__bynkIntPow(2, 10), 1024);
  assert.equal(__bynkIntPow(-3, 3), -27);
  assert.equal(__bynkIntPow(2, 52), 4503599627370496);
  assert.equal(__bynkIntPow(3, 33), 5559060566555523);
  assert.throws(() => __bynkIntPow(2, 53), /past the safe Int range/);
  assert.throws(() => __bynkIntPow(10, 16), /past the safe Int range/);
  assert.throws(() => __bynkIntPow(2, -1), /negative exponent/);
});

test("mod stays exact for operands near the safe limit, and div never returns -0", () => {
  const M = Number.MAX_SAFE_INTEGER;
  assert.equal(__bynkIntMod(M - 1, M), M - 1);
  assert.equal(__bynkIntMod(-(M - 1), M), 1);
  assert.equal(__bynkIntMod(M - 1, -M), -1);
  assert.equal(__bynkIntMod(-(M - 1), -M), -(M - 1));
  assert.ok(!Object.is(__bynkIntDivFloor(0, -5), -0));
  assert.equal(__bynkIntDivFloor(0, -5), 0);
});

test("bitwise and/or/xor/andNot agree with native ops below 2^31", () => {
  assert.equal(__bynkIntAnd(12, 10), 8);
  assert.equal(__bynkIntOr(12, 10), 14);
  assert.equal(__bynkIntXor(12, 10), 6);
  assert.equal(__bynkIntAndNot(12, 10), 4);
});

test("bitwise operations are exact across the full safe range", () => {
  const M = Number.MAX_SAFE_INTEGER; // 2^53 - 1: all 53 bits set
  const bit40 = 2 ** 40;
  assert.equal(__bynkIntAnd(M, bit40 + 5), bit40 + 5);
  assert.equal(__bynkIntOr(bit40, 5), bit40 + 5);
  assert.equal(__bynkIntAnd(__bynkIntOr(bit40, 5), 5), 5);
  assert.equal(__bynkIntXor(M, M), 0);
  assert.equal(__bynkIntXor(M, bit40), M - bit40);
  assert.equal(__bynkIntAndNot(M, bit40), M - bit40);
  assert.equal(__bynkIntOr(2 ** 31, 1), 2 ** 31 + 1);
  assert.equal(__bynkIntAnd(2 ** 32 + 3, 2 ** 32 + 1), 2 ** 32 + 1);
  assert.equal(__bynkIntOr(0, 0), 0);
});

test("shl and shr are exact, and shl faults past the safe range", () => {
  assert.equal(__bynkIntShl(1, 40), 2 ** 40);
  assert.equal(__bynkIntShl(1, 52), 2 ** 52);
  assert.equal(__bynkIntShl(0, 52), 0);
  assert.equal(__bynkIntShl(3, 51), 3 * 2 ** 51);
  assert.throws(() => __bynkIntShl(1, 53), /outside 0\.\.52/);
  assert.throws(() => __bynkIntShl(2, 52), /past the safe Int range/);
  assert.equal(__bynkIntShr(2 ** 52, 52), 1);
  assert.equal(__bynkIntShr(Number.MAX_SAFE_INTEGER, 1), 2 ** 52 - 1);
  assert.equal(__bynkIntShr(5, 1), 2);
  assert.equal(__bynkIntShr(5, 0), 5);
  assert.throws(() => __bynkIntShr(1, -1), /outside 0\.\.52/);
});

test("a negative operand faults in every bitwise operation", () => {
  assert.throws(() => __bynkIntAnd(-1, 1), /negative operand/);
  assert.throws(() => __bynkIntOr(1, -1), /negative operand/);
  assert.throws(() => __bynkIntXor(-1, -1), /negative operand/);
  assert.throws(() => __bynkIntAndNot(1, -1), /negative operand/);
  assert.throws(() => __bynkIntShl(-1, 1), /negative operand/);
  assert.throws(() => __bynkIntShr(-1, 1), /negative operand/);
});

test("#5158 __bynkRange is half open, ascending, and empty when start >= end", () => {
  assert.deepEqual(__bynkRange(0, 3), [0, 1, 2]);
  assert.deepEqual(__bynkRange(-2, 2), [-2, -1, 0, 1]);
  assert.deepEqual(__bynkRange(2, 2), []);
  assert.deepEqual(__bynkRange(5, 1), []);
  // a reversed range is empty however far apart the bounds are, never a fault
  assert.deepEqual(__bynkRange(Number.MAX_SAFE_INTEGER, -Number.MAX_SAFE_INTEGER), []);
});

test("#5158 __bynkRange allows the largest size and faults above it", () => {
  assert.equal(__bynkRange(0, 1_000_000).length, 1_000_000);
  assert.throws(() => __bynkRange(0, 1_000_001), /more than 1000000 elements/);
});

test("#5158 __bynkRange faults on a count that is not a safe integer", () => {
  assert.throws(
    () => __bynkRange(-Number.MAX_SAFE_INTEGER, Number.MAX_SAFE_INTEGER),
    /more than 1000000 elements/,
  );
});

test("#5572 +, - and * are exact up to the edge of the range and fault past it", () => {
  const max = Number.MAX_SAFE_INTEGER;
  assert.equal(__bynkIntAdd(max - 1, 1), max);
  assert.equal(__bynkIntSub(1 - max, 1), -max);
  assert.equal(__bynkIntMul(max, -1), -max);
  assert.throws(() => __bynkIntAdd(max, 1), /^BynkIntOverflow: Int overflow: 9007199254740991 \+ 1 is past the safe Int range$/);
  assert.throws(() => __bynkIntSub(-max, 1), /Int overflow: -9007199254740991 - 1/);
  // 2^53 + 1 rounds to 2^53, which is still outside the range.
  assert.throws(() => __bynkIntAdd(max, 2), /Int overflow/);
  // In range again after a division, and wrong: the case no boundary catches.
  assert.notEqual(Math.trunc((-471157297 * 19136945) / 19136945), -471157297);
  assert.throws(() => __bynkIntMul(-471157297, 19136945), /Int overflow/);
});

test("#5572 pow and shl overflow with the same error, and other faults do not", () => {
  const named = (name: string) => (e: any) => e.name === name;
  assert.throws(() => __bynkIntPow(10, 16), named("BynkIntOverflow"));
  assert.throws(() => __bynkIntShl(3, 52), named("BynkIntOverflow"));
  assert.throws(() => __bynkIntPow(2, -1), named("Error"));
  assert.throws(() => __bynkIntDiv(1, 0), named("Error"));
});
