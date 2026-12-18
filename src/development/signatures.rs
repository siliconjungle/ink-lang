//! Discoverable call shapes. The checker remains authoritative for each use.
//! Numeric signatures come directly from the core tables. Context-sensitive
//! forms keep their type variables and restrictions instead of guessing a type.
use crate::{core::Type, primitives, word};
use serde::Serialize;
use std::sync::OnceLock;

pub(super) const TYPES: &[&str] = &[
    "u32",
    "u64",
    "i32",
    "f32",
    "f64",
    "Bool",
    "String",
    "Int",
    "Unit",
    "List",
    "Buffer",
    "Map",
    "Option",
    "Result",
    "Table",
    "Vec2",
    "Vec3",
    "Vec4",
    "ArithmeticError",
];

#[derive(Debug, Serialize)]
pub(super) struct Parameter {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
}
#[derive(Debug, Serialize)]
pub(super) struct Signature {
    pub label: String,
    pub parameters: Vec<Parameter>,
    pub result: String,
    pub documentation: &'static str,
}
#[derive(Debug, Serialize)]
pub(super) struct Entry {
    pub name: &'static str,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receiver: Option<&'static str>,
    /// Direct receiver requirement, independent of transitive effect checking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receiver_access: Option<&'static str>,
    /// A true value rules out a pure function. False is not a typing grant.
    pub action_only: bool,
    // Original reference v1 primitive default. Read overloads for all forms.
    signature: Option<(Vec<Type>, Type)>,
    pub overloads: Vec<Signature>,
}

impl Entry {
    fn new(name: &'static str, kind: &'static str, receiver: Option<&'static str>) -> Self {
        Self {
            name,
            kind,
            receiver,
            action_only: receiver == Some("Table<K, V>")
                || (receiver == Some("Option<T>") && name == "unwrap_or"),
            receiver_access: if receiver == Some("Table<K, V>") {
                Some(
                    if matches!(
                        name,
                        "put" | "put_many" | "insert" | "replace" | "remove" | "remove_many"
                    ) {
                        "write"
                    } else {
                        "read"
                    },
                )
            } else {
                None
            },
            signature: primitives::signature(name, None).ok(),
            overloads: vec![],
        }
    }
    fn add(&mut self, params: &[(&str, &str)], result: &str, documentation: &'static str) {
        let prefix = self.receiver.map(|t| format!("{t}.")).unwrap_or_default();
        let label = if self.kind == "type" {
            result.to_owned()
        } else if self.kind == "value" {
            format!("{}: {result}", self.name)
        } else {
            let args = params
                .iter()
                .map(|(n, t)| format!("{n}: {t}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{prefix}{}({args}) -> {result}", self.name)
        };
        self.overloads.push(Signature {
            label,
            parameters: params
                .iter()
                .map(|&(name, ty)| Parameter {
                    name: name.into(),
                    ty: ty.into(),
                })
                .collect(),
            result: result.into(),
            documentation,
        });
    }
    pub fn detail(&self) -> &str {
        &self.overloads[0].label
    }
    pub fn hover(&self) -> String {
        self.overloads
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
            + self.overloads[0].documentation
    }
    pub fn matches(&self, query: &str) -> bool {
        self.overloads.iter().any(|o| {
            o.label.to_lowercase().contains(query) || o.documentation.to_lowercase().contains(query)
        })
    }
}
fn fixed(t: &Type) -> String {
    match t {
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::I32 => "i32".into(),
        Type::F32 => "f32".into(),
        Type::F64 => "f64".into(),
        Type::Option(t) => format!("Option<{}>", fixed(t)),
        Type::Bool => "Bool".into(),
        Type::Int => "Int".into(),
        Type::String => "String".into(),
        other => format!("{other:?}"),
    }
}
fn numeric(name: &'static str) -> Entry {
    let mut e = Entry::new(name, "function", None);
    use Type::*;
    let word_op = word::primitive(name);
    let inputs: &[Type] = if primitives::floating_operation(name) {
        &[F32, F64]
    } else if primitives::bit_count(name) || (word_op && word::conversion(name).is_none()) {
        &[U64, U32, I32]
    } else {
        &[U64]
    };
    let names: &[&str] = match name {
        "string_slice" => &["text", "start", "end"],
        "string_find" => &["text", "needle", "start"],
        "string_byte_at" => &["text", "index"],
        "string_concat" => &["left", "right"],
        "f32_div" | "f64_div" => &["dividend", "divisor"],
        n if word::count(n) => &["value", "count"],
        _ => &["value", "other"],
    };
    let doc = match name {
        "string_byte_len" | "string_byte_at" | "string_slice" | "string_find" => {
            "String offsets are UTF-8 byte positions."
        }
        n if word::count(n) => "The shift or rotation count is a u32.",
        n if primitives::floating_operation(n) => {
            "Accepts f32 and f64. Untyped literal trees default to f32 here."
        }
        n if primitives::bit_count(n) => "Accepts u32, u64 and i32. Returns a u32 count.",
        _ if word_op => "Fixed-width integer operation.",
        _ => "Fixed primitive. The checker validates the argument types.",
    };
    for t in inputs {
        let (args, result) = if let Some((input, output)) = word::conversion(name) {
            (vec![input], output)
        } else if word_op {
            (word::arguments(name, t), t.clone())
        } else {
            primitives::signature(name, Some(t)).expect("catalogued core primitive")
        };
        let args = args.iter().map(fixed).collect::<Vec<_>>();
        let params = args
            .iter()
            .enumerate()
            .map(|(i, t)| (names[i], t.as_str()))
            .collect::<Vec<_>>();
        e.add(&params, &fixed(&result), doc);
    }
    e
}

pub(super) fn entries() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(build_entries)
}
fn build_entries() -> Vec<Entry> {
    let mut list: Vec<_> = primitives::NAMES
        .iter()
        .chain(word::NAMES)
        .map(|&n| numeric(n))
        .collect();
    let mut call = |name, kind, params: &[(&str, &str)], result: &str, doc| {
        let mut item = Entry::new(name, kind, None);
        item.add(params, result, doc);
        list.push(item);
    };
    call(
        "Some",
        "constructor",
        &[("value", "T")],
        "Option<T>",
        "Use with an expected option type.",
    );
    call(
        "None",
        "value",
        &[],
        "Option<T>",
        "Write None without parentheses. The context supplies T.",
    );
    call(
        "Ok",
        "constructor",
        &[("value", "T")],
        "Result<T, E>",
        "The surrounding result type supplies E.",
    );
    call(
        "Err",
        "constructor",
        &[("error", "E")],
        "Result<T, E>",
        "The surrounding result type supplies T.",
    );
    call(
        "choose",
        "function",
        &[("condition", "Bool"), ("yes", "T"), ("no", "T")],
        "T",
        "Both branches must have the same type.",
    );
    call(
        "length",
        "function",
        &[("items", "List<T>")],
        "u32",
        "List length as an index.",
    );
    call(
        "sum",
        "function",
        &[("items", "List<N>")],
        "N",
        "N is u32, u64, i32, f32, f64 or Int in a pure function.",
    );
    call(
        "list",
        "constructor",
        &[("items", "T...")],
        "List<T>",
        "Variadic. An empty list requires an expected element type.",
    );
    call(
        "buffer",
        "function",
        &[("items", "List<T>")],
        "Buffer<T>",
        "Local owned storage. Elements must not own temporary storage.",
    );
    call(
        "buffer_fill",
        "function",
        &[("length", "u32"), ("value", "T")],
        "Buffer<T>",
        "Create local owned storage filled with the supplied value.",
    );
    call("parallel_map","function",&[("items","List<T>"),("grain","u32"),("apply","fn(u32, T) -> U")],"List<U>","The callback receives index then item. Preserve order and avoid capturing temporary storage.");
    call(
        "repeat",
        "function",
        &[
            ("bound", "u32"),
            ("initial", "A"),
            ("step", "fn(u32, A) -> A"),
        ],
        "A",
        "The bound must be a literal from 0 through 65536.",
    );
    call(
        "repeat_until",
        "function",
        &[
            ("limit", "u32"),
            ("initial", "A"),
            ("stop", "fn(A) -> Bool"),
            ("step", "fn(u32, A) -> A"),
        ],
        "A",
        "Test the accumulator before each step. The bound may be computed.",
    );
    for n in ["foldl", "foldr"] {
        call(
            n,
            "function",
            &[
                ("items", "List<T>"),
                ("initial", "A"),
                ("step", "fn(T, A) -> A"),
            ],
            "A",
            "The callback receives the item before the accumulator.",
        );
    }
    call(
        "fold_until",
        "function",
        &[
            ("items", "List<T>"),
            ("initial", "A"),
            ("stop", "fn(T, A) -> Bool"),
            ("step", "fn(T, A) -> A"),
        ],
        "A",
        "Stop and step receive the item before the accumulator.",
    );
    for n in ["quot_or", "rem_or"] {
        call(
            n,
            "function",
            &[("dividend", "W"), ("divisor", "W"), ("fallback", "W")],
            "W",
            "W is u32, u64 or i32. Use the fallback on division by zero or overflow.",
        );
    }
    for n in ["checked_add", "checked_sub", "checked_mul"] {
        call(
            n,
            "function",
            &[("left", "W"), ("right", "W")],
            "Result<W, ArithmeticError>",
            "W is u32, u64 or i32. Overflow produces an error.",
        );
    }
    for (count, name, out) in [
        (2, "vec2", "Vec2<T>"),
        (3, "vec3", "Vec3<T>"),
        (4, "vec4", "Vec4<T>"),
    ] {
        call(
            name,
            "constructor",
            &[("x", "T"), ("y", "T"), ("z", "T"), ("w", "T")][..count],
            out,
            "T is u32, i32 or f32.",
        );
    }
    let mut count = Entry::new("count", "function", None);
    for output in ["Int", "u64"] {
        count.add(
            &[("items", "List<T>")],
            output,
            "Defaults to Int. The pure checker also supports a u64 result when expected.",
        );
    }
    list.push(count);
    let mut integer = Entry::new("Int", "constructor", None);
    for from in ["u32", "u64", "i32", "Int"] {
        integer.add(
            &[("value", from)],
            "Int",
            "Mathematical integer conversion. Int is also a type.",
        );
    }
    list.push(integer);
    for &name in TYPES {
        if name == "Int" {
            continue;
        }
        let mut item = Entry::new(name, "type", None);
        let label = match name {
            "List" | "Option" | "Buffer" | "Vec2" | "Vec3" | "Vec4" => format!("{name}<T>"),
            "Table" | "Map" => format!("{name}<K, V>"),
            "Result" => "Result<T, E>".to_string(),
            _ => name.into(),
        };
        item.add(&[], &label, "Type position.");
        list.push(item);
    }
    list.sort_by_key(|s| s.name);
    list
}

pub(super) fn methods() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut entries = vec![];
        let mut method = |receiver, name, params: &[(&str, &str)], result: &str, doc| {
            let mut item = Entry::new(name, "method", Some(receiver));
            item.add(params, result, doc);
            entries.push(item);
        };
        let list = "List<T>";
        method(
            list,
            "concat",
            &[("other", list)],
            list,
            "Preserve the order of both lists.",
        );
        method(
            list,
            "at_or",
            &[("index", "u32"), ("fallback", "T")],
            "T",
            "Read by index with a fallback.",
        );
        for name in ["drop", "take"] {
            method(
                list,
                name,
                &[("count", "u32")],
                list,
                "Counts are measured from the start of the list.",
            );
        }
        for name in ["scan", "sort"] {
            method(
                list,
                name,
                &[],
                list,
                "The pure list operation requires u32, u64 or i32 elements.",
            );
        }
        method(
            list,
            "map",
            &[("apply", "fn(T) -> U")],
            "List<U>",
            "Map each item in order.",
        );
        method(
            list,
            "map_indexed",
            &[("apply", "fn(u32, T) -> U")],
            "List<U>",
            "Pass the index before the item.",
        );
        method(
            list,
            "filter",
            &[("keep", "fn(T) -> Bool")],
            list,
            "Keep matching elements.",
        );
        method(
            list,
            "zip",
            &[("other", "List<U>"), ("apply", "fn(T, U) -> R")],
            "List<R>",
            "Pair items by index.",
        );
        let option = "Option<T>";
        method(
            option,
            "ok_or",
            &[("error", "E")],
            "Result<T, E>",
            "Return an error for None.",
        );
        method(
            option,
            "unwrap_or",
            &[("fallback", "T")],
            "T",
            "Use the fallback for None in an action. In a pure function use match value { Some(x) => x, None => fallback, }.",
        );
        method(
            option,
            "map",
            &[("apply", "fn(T) -> U")],
            "Option<U>",
            "Transform the value when present.",
        );
        method(
            option,
            "fold",
            &[("some", "fn(T) -> R"), ("none", "fn(Unit) -> R")],
            "R",
            "Both callbacks return the same type.",
        );
        let result = "Result<T, E>";
        method(
            result,
            "map",
            &[("apply", "fn(T) -> U")],
            "Result<U, E>",
            "Transform a successful result.",
        );
        method(
            result,
            "map_err",
            &[("apply", "fn(E) -> F")],
            "Result<T, F>",
            "Transform an error.",
        );
        method(
            result,
            "fold",
            &[("ok", "fn(T) -> R"), ("err", "fn(E) -> R")],
            "R",
            "Both callbacks return the same type.",
        );
        let buffer = "Buffer<T>";
        let map = "Map<K, V>";
        let table = "Table<K, V>";
        let local = "Use in a pure function with local owned storage.";
        for (name, out) in [("Buffer", buffer), ("Map", map)] {
            method(
                name,
                "empty",
                &[],
                out,
                "Annotate the expected local collection type.",
            );
            method(out, "len", &[], "u32", local);
        }
        method(
            buffer,
            "at_or",
            &[("index", "u32"), ("fallback", "T")],
            "T",
            local,
        );
        method(
            buffer,
            "set",
            &[("index", "u32"), ("value", "T")],
            buffer,
            local,
        );
        method(
            buffer,
            "swap",
            &[("first", "u32"), ("second", "u32")],
            buffer,
            local,
        );
        method(
            buffer,
            "copy_within",
            &[("source", "u32"), ("destination", "u32"), ("count", "u32")],
            buffer,
            local,
        );
        method(
            buffer,
            "fill_range",
            &[("start", "u32"), ("count", "u32"), ("value", "T")],
            buffer,
            local,
        );
        method(
            buffer,
            "borrow_range",
            &[
                ("start", "u32"),
                ("count", "u32"),
                ("read", "fn(Buffer<T>) -> R"),
            ],
            "R",
            "The scoped callback cannot return temporary storage.",
        );
        method(
            buffer,
            "split_at",
            &[
                ("index", "u32"),
                ("join", "fn(Buffer<T>, Buffer<T>) -> Buffer<T>"),
            ],
            buffer,
            local,
        );
        method(buffer, "map", &[("apply", "fn(T) -> T")], buffer, local);
        method(
            buffer,
            "filter",
            &[("keep", "fn(T) -> Bool")],
            buffer,
            local,
        );
        method(
            buffer,
            "map_indexed",
            &[("apply", "fn(u32, T) -> T")],
            buffer,
            local,
        );
        method(
            buffer,
            "map_parallel",
            &[("grain", "u32"), ("apply", "fn(u32, T) -> T")],
            "Buffer<T>",
            "The callback cannot capture owned temporary storage.",
        );
        method(
            buffer,
            "scan",
            &[],
            buffer,
            "Use a fixed integer or floating-point element type.",
        );
        method(buffer, "append", &[("other", buffer)], buffer, local);
        method(buffer, "push", &[("value", "T")], buffer, local);
        method(buffer, "pop", &[], buffer, local);
        method(buffer, "truncate", &[("length", "u32")], buffer, local);
        method(
            buffer,
            "freeze",
            &[],
            list,
            "Convert a local buffer to a list.",
        );
        method(
            map,
            "get_or",
            &[("key", "K"), ("fallback", "V")],
            "V",
            local,
        );
        method(map, "set", &[("key", "K"), ("value", "V")], map, local);
        method(map, "remove", &[("key", "K")], map, local);
        let read = "Requires a state table root and read or write permission.";
        let write = "Requires a state table root and write permission.";
        for (receiver, doc) in [(map, local), (table, read)] {
            method(receiver, "keys", &[], "List<K>", doc);
            method(receiver, "values", &[], "List<V>", doc);
            method(receiver, "contains", &[("key", "K")], "Bool", doc);
        }
        method(
            "Table",
            "empty",
            &[],
            table,
            "Use to initialize a state table.",
        );
        method(table, "get", &[("key", "K")], "Option<V>", read);
        method(
            table,
            "intersect_keys",
            &[("keys", "List<K>")],
            "List<K>",
            read,
        );
        method(
            table,
            "shared_keys",
            &[("other", "Table<K, U>")],
            "List<K>",
            "Both tables must be readable and have the same key type.",
        );
        method(
            table,
            "sum_by",
            &[("contribution", "fn(V) -> N")],
            "N",
            "Readable state table. N is u32, u64, i32, Int or f32.",
        );
        method(
            table,
            "count_where",
            &[("predicate", "fn(V) -> Bool")],
            "Int",
            read,
        );
        method(table, "put", &[("key", "K"), ("value", "V")], "Unit", write);
        method(
            table,
            "put_many",
            &[("keys", "List<K>"), ("values", "List<V>")],
            "Result<Unit, String>",
            write,
        );
        method(table, "remove", &[("key", "K")], "Option<V>", write);
        method(table, "remove_many", &[("keys", "List<K>")], "Unit", write);
        method(
            table,
            "insert",
            &[("key", "K"), ("value", "V")],
            "Unit",
            "Requires write permission and a known absent key.",
        );
        method(
            table,
            "replace",
            &[("key", "K"), ("value", "V")],
            "Unit",
            "Requires write permission and a known present key.",
        );
        entries.sort_by_key(|s| (s.receiver, s.name));
        entries
    })
}
