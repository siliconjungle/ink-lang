use ink_core::{
    core::CheckedModule,
    maintained_relations::{self, Site},
    syntax::parse,
};
const SOURCE: &str = r#"module indexed_subjects;
record Row { amount:u64, channel:u64, enabled:Bool, }
state Left:Table<u64,Row>=Table.empty();
state Right:Table<u64,Row>=Table.empty();
state Unused:Table<u64,Row>=Table.empty();
fn observe(a:List<Row>,b:List<Row>)->u64{return sum(a.map(fn(r)=>r.amount))+sum(b.map(fn(r)=>r.amount));}
keep total:u64=observe(Left.values(),Right.values());
query joined()->u64 reads(total){return total;}
query parameterised(key:u64)->u64 reads(total){return total+key;}
query singleton()->u64 reads(Left){return sum(Left.values().map(fn(r)=>r.amount));}
change put(key:u64,row:Row)->Unit writes(Left){Left.put(key,row);return ();}
"#;
#[test]
fn endpoints_follow_checked_transitive_effects_and_capabilities() {
    let module = CheckedModule::from_source(parse(SOURCE).unwrap()).unwrap();
    let exported = maintained_relations::subjects(&module).unwrap();
    assert_eq!(exported.source, module.identity().unwrap());
    assert_eq!(exported.subjects.len(), 2);
    for s in exported.subjects {
        assert_eq!(s.roots, vec![0, 1]);
        assert_eq!(s.tables, vec!["Left", "Right"]);
        assert_eq!(
            s.site,
            if s.name == "total" {
                Site::Keep
            } else {
                Site::Query
            }
        );
    }
    let unsupported = CheckedModule::from_source(
        parse(&SOURCE.replace(
            "record Row { amount:u64,",
            "record Row { floating:f32, amount:u64,",
        ))
        .unwrap(),
    )
    .unwrap();
    assert!(maintained_relations::subjects(&unsupported)
        .unwrap()
        .subjects
        .is_empty());
}
#[test]
fn packet_decode_rejects_unbounded_nesting_and_unknown_fields() {
    assert!(maintained_relations::from_bytes(&vec![b'['; 300]).is_err());
    assert!(maintained_relations::from_bytes(br#"{"schema":1,"semantics":"ink-maintained-relations-v1","input_core_sha256":"0","knowledge":{},"projections":[],"joins":[],"trusted":true}"#).is_err());
}
