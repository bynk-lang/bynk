---
level: patch
changelog: The declared type a built-in collection method's call is expected to produce now reaches its lambda, so `xs.map((x) => Ok(x))` in a function declared `-> List[Result[Int, String]]` type-checks instead of failing with `cannot_infer_result_type_params`
---
