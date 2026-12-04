use ink_core::{core::CheckedModule, syntax, value_interfaces::{self, Endpoint}};

const INTERFACE: &str = "refined record Rows{items:List<u32>,} invariant ordered(value.items);fn ordered(xs:List<u32>)->Bool{return foldr(xs.map_indexed(fn(i,x)=>i==0||xs.at_or(i-1,0)<=x),true,fn(x,acc)=>x&&acc);}";
fn checked(extra: &str) -> CheckedModule {
    CheckedModule::from_source(syntax::parse(&format!("module library;{INTERFACE}{extra}")).unwrap()).unwrap()
}
fn source() -> CheckedModule { checked("fn pass(value:Rows)->Rows{return value;}") }
fn target() -> CheckedModule { checked("fn lookup(value:Rows,index:u32)->u32{return value.items.at_or(index,0);}") }
fn endpoint() -> Endpoint { Endpoint { function:"pass".into(), parameter:None } }

#[test]
fn independent_functions_share_actual_predicate_closures_without_unrelated_definitions() {
    let source = source();
    let target = target();
    let link = value_interfaces::check(&source,endpoint(),&target,"lookup",0).unwrap();
    assert_eq!(link.source_endpoint().function,"pass");
    assert_eq!(link.target_function(),"lookup");
    link.require_target(&target).unwrap();
    let extra = checked("fn lookup(value:Rows,index:u32)->u32{return value.items.at_or(index,0);}fn irrelevant(x:u32)->u32{return x+9;}");
    assert!(value_interfaces::check(&source,endpoint(),&extra,"lookup",0).is_ok());
    let shadowed=checked("enum value{Other,}fn lookup(value:Rows,index:u32)->u32{return value.items.at_or(index,0);}");
    assert!(value_interfaces::check(&source,endpoint(),&shadowed,"lookup",0).is_ok(),"implicit value binders must not import a same-named global enum");
    assert!(link.require_target(&extra).is_err(),"the emitted consumer must bind its complete actual source");
}

#[test]
fn same_names_schemas_and_rehashed_metadata_cannot_hide_different_predicates() {
    let source = source();
    let altered = format!("module other;{}fn lookup(value:Rows,index:u32)->u32{{return value.items.at_or(index,0);}}",INTERFACE.replace("<=x","<x"));
    let target = CheckedModule::from_source(syntax::parse(&altered).unwrap()).unwrap();
    assert!(value_interfaces::check(&source,endpoint(),&target,"lookup",0).is_err());
    let fields = checked("fn lookup(value:Rows,index:u32)->u32{return value.items.at_or(index,0);}");
    let mut changed = fields.program().clone();
    changed.functions.iter_mut().find(|f|f.name=="ordered").unwrap().body = syntax::Expr::Bool(true);
    let changed = CheckedModule::from_source(changed).unwrap();
    assert!(value_interfaces::check(&source,endpoint(),&changed,"lookup",0).is_err());
}

#[test]
fn parameter_endpoints_have_separate_checked_demand_and_bad_positions_reject() {
    let source = source();let target = target();
    let from = Endpoint {function:"pass".into(),parameter:Some(0)};
    let link = value_interfaces::check(&source,from,&target,"lookup",0).unwrap();
    assert!(matches!(link.source_demand(),ink_core::input_demand::Demand::All));
    assert!(matches!(link.target_demand(),ink_core::input_demand::Demand::Record(_)));
    assert!(value_interfaces::check(&source,endpoint(),&target,"lookup",1).is_err());
    assert!(value_interfaces::check(&source,endpoint(),&target,"lookup",2).is_err());
    assert!(value_interfaces::check(&source,Endpoint{function:"missing".into(),parameter:None},&target,"lookup",0).is_err());
}

#[test]
fn stateful_modules_and_owned_endpoints_never_gain_shared_storage() {
    let source = source();
    let stateful = checked("state T:Table<u32,u32>=Table.empty();fn lookup(value:Rows,index:u32)->u32{return value.items.at_or(index,0);}");
    assert!(value_interfaces::check(&source,endpoint(),&stateful,"lookup",0).is_err());
    let owned = CheckedModule::from_source(syntax::parse("module owned;fn take(value:Buffer<u32>)->Buffer<u32>{return value;}").unwrap()).unwrap();
    assert!(value_interfaces::check(&owned,Endpoint{function:"take".into(),parameter:Some(0)},&owned,"take",0).is_err());
}
