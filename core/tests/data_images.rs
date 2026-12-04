use ink_core::{analysis, core::{CheckedModule, Expr}, data_images::{self, Request}, syntax};

fn module(body: &str) -> CheckedModule {
    CheckedModule::from_source(syntax::parse(body).unwrap()).unwrap()
}
fn request(source: &CheckedModule, generator: &str) -> Request {
    let function = &source.program().functions[0];
    let paths = analysis::paths(&function.body);
    let site = paths.iter().find(|(address, _)| {
        let mut found = false;
        analysis::walk(&function.body, |e| {
            if e as *const Expr as usize == **address && matches!(e, Expr::Call(n, _) if n == "list") { found = true; }
        });
        found
    }).unwrap();
    Request { function: function.name.clone(), path: site.1.clone(),
        generator: module(generator), entry: "make".into() }
}
const SOURCE: &str = "module image;fn asset()->List<u32>{return [4294967295,0,1];}";
const GENERATOR: &str = "module generator;fn make()->List<u32>{return [4294967295,4294967295+1,4294967295+2];}";

#[test]
fn complete_wrapping_values_bind_the_exact_original_source_and_site() {
    let source = module(SOURCE);
    let images = data_images::check(&source, vec![request(&source, GENERATOR)], 10000).unwrap();
    assert_eq!(images.images().len(), 1);
    assert_eq!(images.sites(&source).unwrap().len(), 1);
    let changed = module(&SOURCE.replace(",1]", ",2]"));
    assert!(images.sites(&changed).unwrap_err().contains("source mismatch"));
    let renamed = module(&SOURCE.replace("fn asset", "fn other"));
    assert!(images.sites(&renamed).is_err());
}

#[test]
fn wrong_tail_wrong_length_and_wrong_numeric_type_never_admit() {
    let source = module(SOURCE);
    for generator in [
        "module g;fn make()->List<u32>{return [4294967295,0,2];}",
        "module g;fn make()->List<u32>{return [4294967295,0];}",
        "module g;fn make()->List<u64>{return [4294967295,0,1];}",
        "module g;fn make(x:u32)->List<u32>{return [4294967295,0,x];}",
    ] {
        assert!(data_images::check(&source, vec![request(&source, generator)], 10000).is_err());
    }
    let wide = module("module w;fn asset()->List<u64>{return [4294967295,0,1];}");
    assert!(data_images::check(&wide, vec![request(&wide, GENERATOR)], 10000).is_err());
}

#[test]
fn contextual_and_lazy_literal_sites_are_typed_at_their_original_position() {
    let source = module("module image;fn asset(flag:Bool)->List<u32>{return if flag {[4294967295,0,1]} else {[]};}");
    let function = &source.program().functions[0];
    let paths = analysis::paths(&function.body);
    let mut path = None;
    analysis::walk(&function.body, |e| {
        if matches!(e, Expr::Call(n, xs) if n == "list" && xs.len() == 3) {
            path = Some(paths[&(e as *const Expr as usize)].clone());
        }
    });
    let request = Request { function: function.name.clone(), path: path.unwrap(),
        generator: module(GENERATOR), entry: "make".into() };
    assert!(data_images::check(&source, vec![request], 10000).is_ok());
}

#[test]
fn stale_paths_duplicate_sites_state_and_exhaustion_reject() {
    let source = module(SOURCE);
    let mut bad = request(&source, GENERATOR); bad.path = vec![999];
    assert!(data_images::check(&source, vec![bad], 10000).is_err());
    assert!(data_images::check(&source, vec![request(&source, GENERATOR), request(&source, GENERATOR)], 10000).is_err());
    assert!(data_images::check(&source, vec![request(&source, GENERATOR)], 1).is_err());
    assert!(data_images::check(&source, vec![request(&source, GENERATOR)], 10_000_001).is_err());
    let mut stateful = request(&source, GENERATOR);
    stateful.generator = module("module g;state X:Table<u32,u32>=Table.empty();fn make()->List<u32>{return [4294967295,0,1];}");
    assert!(data_images::check(&source, vec![stateful], 10000).is_err());
}
