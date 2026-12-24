# Language surface

Read this when you change surface elaboration, generics, contracts or source laws. The rules in the root `AGENTS.md` still apply.

Generic surface elaboration now lives in core/src/surface.rs. Type/constant
parameters, payload enums, exhaustive matching, fixed shapes, finite loops and
nonescaping pure callbacks elaborate into existing values/records/sums and checked
lexical bindings. Preserve hygienic names, explicit resource bounds and normal
purity/ownership/descent checks; template provenance grants no authority. New
value operations bind executable-core V8; action Bind/fold bind typed-actions V3.
Algorithms/laws remain in ink-knowledge (libraries and finite-list producer).
Do not restore the JavaScript fold shortcut. Keep docs/generic-language-foundations.md
coverage, source/transport limits and remaining machinery explicit. Both new
mandatory CPU suites include complete Rust/JS/Wasm comparisons; GPU host
fallback does not close the broad GPU gap.

Fallible requires/ensures clauses erase to checked readonly callbacks, lazy branches
and hygienic result bindings. Preserve declaration order, original parameter
captures, single result evaluation, explicit Result errors and transaction rollback.
They are validations, not static assumptions. External emit-laws authoring must
check ordinary canonical laws, explicit conditions/dependencies and portable
definition contexts; executable source still rejects inline rewrites and `law`
declarations. `law` is the one source form for laws (`rewrite` is its concrete
case); general laws (type parameters, assumptions) carry ink-general-laws-v1
and reach programs only through concrete instances that prove their assumptions. Exact Int
correspondence uses the same bounded polynomial machinery with exact coefficients,
never wrapping coefficients. Keep finite laws and authored algorithms in knowledge.
