use ink_core::{core::CheckedModule, eval, syntax};

#[test]
fn equality_supplies_context_for_nested_sum_constructors() {
    let source = r#"module composite_equality;
fn some()->Bool{let x:Option<Array<u32,2>>=Some(array<u32,2>([3,4]));return x==Some(array<u32,2>([3,4]));}
fn none()->Bool{let x:Option<List<u32>>=None;return x==None;}
fn ok()->Bool{let x:Result<Option<u32>,String>=Ok(Some(7));return x==Ok(Some(7));}
fn error()->Bool{let x:Result<u32,String>=Err("stop");return x==Err("stop");}
fn unequal()->Bool{let x:Option<List<u32>>=Some([3]);return x!=Some([4]);}
fn payload()->Bool{let x:Option<f32>=Some(f32_from_bits(2141266757));return x==Some(f32_from_bits(2141266757));}
"#;
    let module = CheckedModule::from_source(syntax::parse(source).unwrap()).unwrap();
    for name in ["some", "none", "ok", "error", "unequal", "payload"] {
        assert_eq!(eval::call(module.program(), name, vec![], &mut 100_000).unwrap(), eval::Value::Bool(true), "{name}");
    }
    let invalid = "module invalid_equality;fn entry()->Bool{let x:Option<u32>=Some(7);return x==Some(false);}";
    assert!(syntax::parse(invalid).and_then(CheckedModule::from_source).is_err());
}
