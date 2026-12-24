/// Embedded modules shared by the loader, API index and editor.
pub const STANDARD: &[(&str, &str)] = &[
    ("std:words", include_str!("../stdlib/words.ink")),
    ("std:random", include_str!("../stdlib/random.ink")),
    ("std:generation", include_str!("../stdlib/generation.ink")),
    ("std:lists", include_str!("../stdlib/lists.ink")),
    ("std:render", include_str!("../stdlib/render.ink")),
    ("std:depth", include_str!("../stdlib/depth.ink")),
    ("std:graphics", include_str!("../stdlib/graphics.ink")),
    ("std:application", include_str!("../stdlib/application.ink")),
    ("std:text", include_str!("../knowledge/libraries/text.ink")),
    ("std:math", include_str!("../knowledge/libraries/math.ink")),
    ("std:libm", include_str!("../knowledge/libraries/libm.ink")),
    ("std:trig", include_str!("../knowledge/libraries/trig.ink")),
    (
        "std:power",
        include_str!("../knowledge/libraries/power.ink"),
    ),
    (
        "std:remainder",
        include_str!("../knowledge/libraries/remainder.ink"),
    ),
    (
        "std:approximation",
        include_str!("../knowledge/libraries/approximation.ink"),
    ),
    (
        "std:neural",
        include_str!("../knowledge/libraries/neural.ink"),
    ),
    (
        "std:learning",
        include_str!("../knowledge/libraries/learning.ink"),
    ),
    (
        "std:policy_gradient",
        include_str!("../knowledge/libraries/policy_gradient.ink"),
    ),
    (
        "std:objective",
        include_str!("../knowledge/libraries/objective.ink"),
    ),
    (
        "std:search",
        include_str!("../knowledge/libraries/search.ink"),
    ),
    (
        "std:learning_session",
        include_str!("../knowledge/libraries/learning_session.ink"),
    ),
    (
        "std:autodiff",
        include_str!("../knowledge/libraries/autodiff.ink"),
    ),
    (
        "std:prepared_text",
        include_str!("../knowledge/libraries/prepared_text.ink"),
    ),
    (
        "std:prepared_complex_text",
        include_str!("../knowledge/libraries/prepared_complex_text.ink"),
    ),
    (
        "std:bit_automata",
        include_str!("../knowledge/libraries/bit_automata.ink"),
    ),
    ("std:json", include_str!("../knowledge/libraries/json.ink")),
    (
        "std:binary64_decimal",
        include_str!("../knowledge/libraries/binary64_decimal.ink"),
    ),
];
