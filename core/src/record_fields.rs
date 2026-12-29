//! Resolve fields in source order without reordering checks or diagnostics.
//! A checker can see an invalid program, including duplicate declarations.
//! Always resolve a name to its first declaration.
use crate::syntax::Type;
use std::collections::HashMap;

pub(crate) enum RecordFields<'a> {
    Small(&'a [(String, Type)], u32),
    Wide(HashMap<&'a str, (&'a Type, bool)>),
}

pub(crate) struct Field<'a> {
    pub(crate) ty: &'a Type,
    pub(crate) repeated: bool,
}

impl<'a> RecordFields<'a> {
    pub(crate) fn new(schema: &'a [(String, Type)]) -> Self {
        // A bit per declaration keeps common literals allocation-free.
        // On wider records build one index instead of scanning the schema
        // for every field. Never use hash iteration to choose check order.
        if schema.len() <= u32::BITS as usize {
            return Self::Small(schema, 0);
        }
        let mut fields = HashMap::with_capacity(schema.len());
        for (name, ty) in schema {
            fields.entry(name.as_str()).or_insert((ty, false));
        }
        Self::Wide(fields)
    }

    pub(crate) fn visit(&mut self, name: &str) -> Option<Field<'a>> {
        match self {
            Self::Small(schema, seen) => {
                let pos = schema.iter().position(|(field, _)| field == name)?;
                let bit = 1u32 << pos;
                let repeated = *seen & bit != 0;
                *seen |= bit;
                Some(Field {
                    ty: &schema[pos].1,
                    repeated,
                })
            }
            Self::Wide(fields) => {
                let (ty, seen) = fields.get_mut(name)?;
                Some(Field {
                    ty,
                    repeated: std::mem::replace(seen, true),
                })
            }
        }
    }
}
