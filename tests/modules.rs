use serde_json::{json, Value};
use std::{fs, path::Path};
use verified_language::{core::CheckedModule, eval, modules, stateful::Runtime};
#[path = "support/parity.rs"]
mod parity;

#[test]
fn planned_rust_build_exports_source_qualified_types() {
    use std::process::Command;
    let dir = Path::new("build/rust-source-types");
    let project = dir.join("project");
    let source = dir.join("root.ink");
    let plan = dir.join("loans.json");
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("nested.ink"), r#"module demo.nested;
        enum Mode { Ready, Waiting, }
        record Value { count: u32, mode: Mode, }
    "#).unwrap();
    fs::write(&source, r#"module demo;
        import "nested.ink" as child;
        record nested { count: u32, }
        pub fn make(value: nested) -> child.Value {
            return child.Value { count: value.count, mode: child.Mode.Ready };
        }
        query inspect(value: nested) -> child.Value { return make(value); }
    "#).unwrap();
    let run = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    };
    run(Command::new(env!("CARGO_BIN_EXE_ink"))
        .arg("emit-parameter-loans").arg(&source).arg("-o").arg(&plan));
    run(Command::new(env!("CARGO_BIN_EXE_ink"))
        .arg("build").arg(&source).arg("--plan").arg(&plan)
        .args(["--target", "rust", "-o"]).arg(&project));
    fs::create_dir_all(project.join("tests")).unwrap();
    fs::write(project.join("tests/host.rs"), r#"
        use compiled_state::{State, ink_types::m_demo::{
            l_nested, m_nested::{l_Mode, l_Value},
        }};

        #[test]
        fn call_without_json() {
            let mut state = State::new();
            let value: l_Value = state.function_l_make(l_nested { l_count: 7 });
            assert_eq!(value.l_count, 7);
            assert_eq!(value.l_mode, l_Mode::l_Ready);
            let reply = state.invoke_view_l_inspect(l_nested { l_count: 8 }).unwrap();
            assert_eq!(reply.result.l_count, 8);
            assert_eq!(reply.result.l_mode, l_Mode::l_Ready);
        }
    "#).unwrap();
    run(Command::new(env!("CARGO"))
        .args(["test", "--quiet", "--offline", "--manifest-path"])
        .arg(project.join("Cargo.toml"))
        .arg("--target-dir").arg(project.join("target"))
        .args(["--test", "host"]));
}

#[test]
fn imported_initializer_types_follow_records_and_refresh_after_dependency_edits() {
    let dir = Path::new("build/module-imported-initializers");
    fs::create_dir_all(dir).unwrap();
    let leaf = dir.join("leaf.ink");
    let entry = dir.join("main.ink");
    let source = r#"module leaf;
        record Detail { amount:u32, }
        fn start()->u32 {return 2;}
    "#;
    fs::write(&leaf, source).unwrap();
    fs::write(dir.join("bag.ink"), r#"module bag;
        import "leaf.ink" as data;
        record Bag { details:data.Detail, }
        fn make()->Bag {
            var amount=data.start();
            amount=amount+1;
            return Bag{details:data.Detail{amount:amount}};
        }
    "#).unwrap();
    let main = r#"module main;
        import "bag.ink" as bag;
        import "leaf.ink" as data;
        fn run()->u32 {
            let b=bag.make();
            var n=b.details.amount;
            var other=data.start();
            for i in 0..2 {n=n+other;}
            return n;
        }
    "#;
    fs::write(&entry, main).unwrap();
    let mut session = modules::Incremental::default();
    let mut read = || session.read_checked(&entry, &modules::FileSources, Default::default());
    for _ in 0..2 {
        let loaded = read().unwrap().0;
        assert_eq!(eval::call(&loaded.program, "run", vec![], &mut 1000).unwrap(), eval::Value::U32(7));
    }
    fs::write(&leaf, source.replace("start()->u32 {return 2;", "start()->Bool {return true;")).unwrap();
    assert!(read().is_err(), "old call result leaked into the new program");
    fs::write(&leaf, source).unwrap();
    fs::write(&entry, main.replace("n=n+other", "n=false")).unwrap();
    assert!(read().is_err(), "linked types must still check assignments");
    fs::write(&entry, main).unwrap();
    assert!(read().is_ok());
}

#[test]
fn local_import_shadowing_is_lexical_in_blocks_callbacks_and_loops() {
    let dir = Path::new("build/module-lexical-imports");
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("points.ink"), r#"
        module points;
        record Point { x:u32, }
        fn make(n:u32)->Point {return Point{x:n};}
        fn x(n:u32)->u32 {return n+1;}
        fn pair(left:u32,right:u32)->u32 {return left+right;}
    "#).unwrap();
    fs::write(dir.join("main.ink"), r#"
        module main;
        import "points.ink" as p;
        fn param(p:p.Point)->u32 {return p.x;}
        fn run()->u32 {
            let rows=[p.make(2),p.make(3)];
            let mapped=rows.map(fn(p)=>param(p)+p.x);
            let n=p.pair(mapped.at_or(1,0),p.x(2));
            var total:u32=0;
            for p in rows {total=total+p.x;}
            if total==5 {
                let p=p.make(n);
                total=total+p.x;
            }
            return p.x(total);
        }
    "#).unwrap();
    let program = modules::load(dir.join("main.ink")).unwrap().program;
    CheckedModule::from_source(program.clone()).unwrap();
    assert_eq!(
        eval::call(&program, "run", vec![], &mut 10_000).unwrap(),
        eval::Value::U32(15),
    );
}
#[test]
fn imported_callback_parameters_shadow_same_named_helpers() {
    let dir=Path::new("build/module-callback-shadowing");
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("library.ink"),"module shadowing_library;
      fn unique(x:u32)->Bool{return true;}
      fn apply(x:u32,unique:fn(u32)->Bool)->Bool{return unique(x);}").unwrap();
    fs::write(dir.join("main.ink"),"module shadowing_root;
      import \"library.ink\" as helper;
      fn run(x:u32)->Bool{return helper.apply(x,fn(n)=>n==7);}").unwrap();
    let p=modules::load(dir.join("main.ink")).unwrap().program;
    CheckedModule::from_source(p.clone()).unwrap();
    for (input,want) in [(7,true),(8,false)] {
      assert_eq!(eval::call(&p,"run",vec![eval::Value::U32(input)],&mut 10_000).unwrap(),eval::Value::Bool(want));
    }
}
#[test]
fn imported_generic_templates_and_aliases_are_linked_before_elaboration() {
    let dir = Path::new("build/generic-modules");
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("helpers.ink"),
        r#"module helpers;
      type Sequence<T>=List<T>;record Pair<T>{left:T,right:T,}
      enum Message<T>{Empty,Value(T),}
      fn apply<T>(x:T,f:fn(T)->T)->T{return f(x);}
      fn size<T,const N:u32>(xs:Array<T,N>)->u32{return N;}
      fn message()->Message<u32>{return Message<u32>.Value(7);}
      fn id<T>(x:T)->T{return x;}
      fn pair<T>(x:T)->Pair<T>{return Pair<T>{left:id<T>(x),right:x};}
    "#,
    )
    .unwrap();
    fs::write(
        dir.join("main.ink"),
        r#"module root;import "helpers.ink" as helpers;
      type Values=helpers.Sequence<u32>;
      fn make(x:u32)->helpers.Pair<u32>{return helpers.pair<u32>(x);}
      type Message=helpers.Message<u32>;
      fn checked_imports()->u32{let m=helpers.message();let v=match m{helpers.Message.Empty=>0,helpers.Message.Value(v)=>v,};return helpers.apply<u32>(v,fn(x)=>x+helpers.size<u32,2>(array<u32,2>([1,2])));}
      fn first(xs:Values)->u32{return helpers.id<u32>(xs.at_or(0,0));}
    "#,
    )
    .unwrap();
    let loaded = modules::load(dir.join("main.ink")).unwrap();
    let p = loaded.program;
    CheckedModule::from_source(p.clone()).unwrap();
    assert_eq!(
        eval::call(&p, "checked_imports", vec![], &mut 10000)
            .unwrap()
            .json(),
        json!(9)
    );
    assert_eq!(
        eval::call(&p, "make", vec![eval::Value::U32(7)], &mut 1000)
            .unwrap()
            .json(),
        json!({"left":7,"right":7})
    );
    assert_eq!(
        eval::call(
            &p,
            "first",
            vec![eval::Value::List(vec![eval::Value::U32(8)])],
            &mut 1000
        )
        .unwrap()
        .json(),
        json!(8)
    );
}
#[test]
fn imported_function_type_failure_identifies_its_original_declaration() {
    let dir = Path::new("build/module-type-diagnostic");
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("main.ink"), "module entry; import \"helpers.ink\" as helpers; fn root(x:u32)->Bool{return helpers.bad(x);}").unwrap();
    fs::write(dir.join("helpers.ink"), "module helpers;\n// λ source locations count characters\nfn bad(x:u32)->Bool{return x+1;}\n").unwrap();
    let error = modules::load(dir.join("main.ink")).err().unwrap();
    assert!(error.contains("helpers.ink:3:1:"), "{error}");
    assert!(error.contains("fn bad(x:u32)->Bool"), "{error}");
    assert!(!error.contains("ink_m"), "{error}");
    fs::write(
        dir.join("helpers.ink"),
        "module helpers; fn bad(x:u32)->Bool{return x>0;}",
    )
    .unwrap();
    let program = modules::load(dir.join("main.ink")).unwrap().program;
    assert_eq!(
        eval::call(&program, "root", vec![eval::Value::U32(2)], &mut 1000)
            .unwrap()
            .json(),
        json!(true)
    );
}
#[test]
fn imports_types_state_events_and_standard_helpers_lower_identically() {
    let loaded = modules::load("examples/modules/main.ink").unwrap();
    assert_eq!(loaded.files.len(), 4);
    let first = CheckedModule::from_source(loaded.program.clone())
        .unwrap()
        .identity()
        .unwrap();
    assert_eq!(
        first,
        CheckedModule::from_source(modules::load("examples/modules/main.ink").unwrap().program)
            .unwrap()
            .identity()
            .unwrap()
    );
    let p = loaded.program;
    let mut state = Runtime::new(p.clone()).unwrap();
    let id = format!("{:032x}", 1);
    let steps = vec![
        json!({"call":"put","args":[id,137]}),
        json!({"call":"get","args":[id]}),
        json!({"pure":"prefixes","args":[[1,u32::MAX,2]],"expect_gpu":true}),
        json!({"pure":"clamp","args":[u32::MAX]}),
        json!({"call":"put","args":[id,3]}),
        json!({"call":"get","args":[id]}),
    ];
    let expected:Vec<Value>=steps.iter().map(|step|{
  let reply=if let Some(name)=step["pure"].as_str(){let f=p.functions.iter().find(|f|f.name==name).unwrap();let inputs=step["args"].as_array().unwrap().iter().zip(&f.params).map(|(v,(_,t))|eval::Value::from_program_json(v,t,&p).unwrap()).collect();json!({"value":eval::call(&p,name,inputs,&mut 1000000).unwrap().json()})}else{json!({"outcome":state.invoke_json(step["call"].as_str().unwrap(),&step["args"]).unwrap().json()})};json!({"reply":reply,"snapshot":state.checkpoint_portable().unwrap()})
 }).collect();
    parity::conformance(
        "modules-parity",
        p,
        &fs::read_to_string("examples/modules/main.ink").unwrap(),
        steps,
        expected,
    );
}
#[test]
fn imported_value_assignments_share_state_and_rollback_across_all_targets() {
    let dir=Path::new("build/module-value-assignment");
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("library.ink"),r#"module shared.counter;
        state Counter:u32=3;
        keep Twice:u32=Counter+Counter;
        event changed:u32;
    "#).unwrap();
    let source=r#"module composed;
        import "library.ink" as lib;
        import "library.ink" as same;
        state Own:u32=0;
        change update(value:u32,reject:Bool)->Result<u32,String>
            reads(lib.Counter,lib.Twice,Own) writes(lib.Counter,Own) emits(lib.changed) {
            lib.Counter=value;
            Own=value+1;
            emit lib.changed(lib.Counter);
            return choose(reject,Err("declined"),Ok(lib.Twice+Own));
        }
        query inspect()->List<u32> reads(lib.Counter,same.Twice,Own){return [lib.Counter,same.Twice,Own];}
        fn increment(xs:List<u32>)->List<u32>{return xs.map(fn(x)=>x+1);}
    "#;
    fs::write(dir.join("main.ink"),source).unwrap();
    let loaded=modules::load(dir.join("main.ink")).unwrap();
    assert_eq!(loaded.files.len(),2);
    assert_eq!(loaded.program.states.len(),2);
    let mut state=Runtime::new(loaded.program.clone()).unwrap();
    let steps=vec![json!({"call":"inspect","args":[]}),
        json!({"call":"update","args":[7,false]}),json!({"call":"inspect","args":[]}),
        json!({"call":"update","args":[10,true]}),json!({"call":"inspect","args":[]}),
        json!({"pure":"increment","args":[[0,u32::MAX,17]],"expect_gpu":true})];
    let mut expected=vec![];
    for step in &steps {
        let reply=if step.get("pure").is_some(){json!({"value":[1,0,18]})}
            else{json!({"outcome":state.invoke_json(step["call"].as_str().unwrap(),&step["args"]).unwrap().json()})};
        expected.push(json!({"reply":reply,"snapshot":state.checkpoint_portable().unwrap()}));
    }
    assert_eq!(expected[2]["reply"]["outcome"]["result"],json!([7,14,8]));
    assert_eq!(expected[2]["snapshot"],expected[3]["snapshot"]);
    assert_eq!(expected[2]["snapshot"],expected[4]["snapshot"]);
    parity::conformance("module-value-assignment-parity",loaded.program,source,steps,expected);

    for invalid in [
        r#"module bad;import "library.ink" as lib;change put()->u32{lib.Counter=1;return 1;}"#,
        r#"module bad;import "library.ink" as lib;fn put()->u32{lib.Counter=1;return 1;}"#,
        r#"module bad;import "library.ink" as lib;change put()->u32 writes(lib.Counter){lib.Counter=true;return 1;}"#,
    ] {
        fs::write(dir.join("bad.ink"),invalid).unwrap();
        assert!(modules::load(dir.join("bad.ink")).and_then(|m|CheckedModule::from_source(m.program)).is_err());
    }
    fs::write(dir.join("private.ink"),"module private_counter;private state Counter:u32=0;").unwrap();
    fs::write(dir.join("bad.ink"),r#"module bad;import "private.ink" as lib;change put()->u32 writes(lib.Counter){lib.Counter=1;return 1;}"#).unwrap();
    assert!(modules::load(dir.join("bad.ink")).err().unwrap().contains("private state"));
}

#[test]
fn linking_preserves_fields_and_shadowed_local_values() {
    let dir = Path::new("build/module-shadowing");
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("library.ink"),"module lib; record Point{x:u32,} fn x(x:u32)->u32{return x+1;} fn point(p:Point)->u32{return p.x;} fn nested(x:u32)->u32{let x:u32=x+1;return x*2;}").unwrap();
    fs::write(dir.join("main.ink"),"module main; import \"library.ink\" as lib; fn answer(x:u32)->u32{return lib.x(x)+lib.point(lib.Point{x:2})+lib.nested(x);}").unwrap();
    let loaded = modules::load(dir.join("main.ink")).unwrap();
    let value = eval::call(
        &loaded.program,
        "answer",
        vec![eval::Value::U32(3)],
        &mut 10000,
    )
    .unwrap()
    .json();
    assert_eq!(value, json!(14));
    fs::write(dir.join("main.ink"), "module shop.main; /* lib.absent record bogus */ import \"library.ink\" as lib; record Wrapped{lib:lib.Point,} fn field(w:Wrapped)->u32{return w.lib.x;}").unwrap();
    let loaded = modules::load(dir.join("main.ink")).unwrap();
    CheckedModule::from_source(loaded.program.clone()).unwrap();
    let field = loaded
        .program
        .functions
        .iter()
        .find(|f| f.name == "field")
        .unwrap();
    let argument = eval::Value::from_program_json(
        &json!({"lib":{"x":9}}),
        &field.params[0].1,
        &loaded.program,
    )
    .unwrap();
    assert_eq!(
        eval::call(&loaded.program, "field", vec![argument], &mut 1000)
            .unwrap()
            .json(),
        json!(9)
    );
    let identity = CheckedModule::from_source(loaded.program)
        .unwrap()
        .identity()
        .unwrap();
    let source = fs::read_to_string(dir.join("main.ink"))
        .unwrap()
        .replace("as lib;", "as library;")
        .replace("lib.Point", "library.Point");
    fs::write(dir.join("main.ink"), source).unwrap();
    assert_eq!(
        identity,
        CheckedModule::from_source(modules::load(dir.join("main.ink")).unwrap().program)
            .unwrap()
            .identity()
            .unwrap()
    );
    fs::write(dir.join("main.ink"),"module main; import \"library.ink\" as lib;\nfn broken(p:lib.Point)->u32{ return p.x + ; }").unwrap();
    let error = modules::load(dir.join("main.ink")).err().unwrap();
    assert!(error.contains("main.ink:2:"), "{error}");
}
#[test]
fn imports_reject_cycles_unknown_exports_namespaces_and_module_collisions() {
    let parsed = verified_language::syntax::parse_with_record_names(
        "module Test; fn fake()->UnknownRecord{return UnknownRecord{};}",
        ["UnknownRecord".to_string()],
    )
    .unwrap();
    assert!(
        CheckedModule::from_source(parsed).is_err(),
        "recognizing a constructor must not grant a type"
    );
    let dir = Path::new("build/module-invalid");
    fs::create_dir_all(dir).unwrap();
    fs::write(
        dir.join("a.ink"),
        "module a; import \"b.ink\" as b; fn x(x:u32)->u32{return x;}",
    )
    .unwrap();
    fs::write(
        dir.join("b.ink"),
        "module b; import \"a.ink\" as a; fn y(x:u32)->u32{return x;}",
    )
    .unwrap();
    assert!(modules::load(dir.join("a.ink"))
        .err()
        .unwrap()
        .contains("cycle"));
    fs::write(dir.join("b.ink"), "module b; fn y(x:u32)->u32{return x;}").unwrap();
    for (source, message) in [
        (
            "module a; import \"b.ink\" as b; fn x(x:u32)->u32{return b.absent(x);}",
            "has no declaration",
        ),
        (
            "module a; import \"b.ink\" as b; fn x(b:u32)->u32{return b;} fn z()->u32{return b.absent(0);}",
            "has no declaration",
        ),
        (
            "module a; import \"b.ink\" as b; fn b(x:u32)->u32{return x;}",
            "conflicts",
        ),
        (
            "module a; import \"b.ink\"; fn x(x:u32)->u32{return x;}",
            "explicit namespace",
        ),
    ] {
        fs::write(dir.join("a.ink"), source).unwrap();
        assert!(
            modules::load(dir.join("a.ink"))
                .err()
                .unwrap()
                .contains(message),
            "{message}"
        );
    }
    fs::write(
        dir.join("a.ink"),
        "module a; import \"b.ink\" as b; fn x(x:u32)->u32{return x;}",
    )
    .unwrap();
    fs::write(dir.join("b.ink"), "module a; fn y(x:u32)->u32{return x;}").unwrap();
    assert!(modules::load(dir.join("a.ink"))
        .err()
        .unwrap()
        .contains("declared by both"));
}

#[test]
fn embedded_bit_automata_module_captures_its_source_and_checks_literals() {
    let loaded=verified_language::modules::load("examples/bit-automata.ink").unwrap();
    assert!(loaded.files.iter().any(|file|file.path.to_string_lossy()=="std:bit_automata"&&file.source==include_str!("../knowledge/libraries/bit_automata.ink")));
    let function=loaded.program.functions.iter().find(|f|f.name=="compile_literal").unwrap();
    let value=verified_language::eval::Value::from_program_json(&serde_json::json!([1,2,1]),&function.params[0].1,&loaded.program).unwrap();
    let result=verified_language::eval::call(&loaded.program,"compile_literal",vec![value],&mut 1_000_000).unwrap().json();
    let mut masks=vec![0u32;256];masks[1]=5;masks[2]=2;
    assert_eq!(result,serde_json::json!({"Some":{"masks":masks,"accept":4,"width":3}}));
}

#[test]
fn imported_record_spread_initializer_keeps_qualified_function_scope() {
    let dir=Path::new("build/module-spread-import");fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("library.ink"),"module lib;record R{x:u32,y:u32,}fn make()->R{return R{x:3,y:4};}").unwrap();
    fs::write(dir.join("main.ink"),r#"module main;import "library.ink" as lib;
      fn run()->u32{let r=lib.R{..lib.make(),y:9};return r.x+r.y;}"#).unwrap();
    let p=modules::load(dir.join("main.ink")).unwrap().program;CheckedModule::from_source(p.clone()).unwrap();
    assert_eq!(eval::call(&p,"run",vec![],&mut 10000).unwrap(),eval::Value::U32(12));
}

#[test]
fn large_linked_graphs_keep_a_file_limit() {
    let directory = Path::new("build/module-file-limit");
    fs::create_dir_all(directory).unwrap();
    let entry = directory.join("main.ink");
    let mut imports = String::from("module entry;\n");
    for index in 1..=128 {
        let name = format!("module_{index}");
        fs::write(
            directory.join(format!("{name}.ink")),
            format!("module {name}; fn value() -> u32 {{ return {index}; }}"),
        )
        .unwrap();
        imports.push_str(&format!("import \"{name}.ink\" as {name};\n"));
        if index == 127 {
            let source = format!("{imports}fn run() -> u32 {{ return module_127.value(); }}");
            fs::write(&entry, source).unwrap();
            let loaded = modules::load(&entry).unwrap();
            assert_eq!(loaded.files.len(), 128);
            assert_eq!(
                eval::call(&loaded.program, "run", vec![], &mut 10_000).unwrap(),
                eval::Value::U32(127)
            );
        }
    }
    fs::write(&entry, imports).unwrap();
    assert_eq!(
        modules::load_with_limits(&entry, modules::ModuleLimits::RESTRICTED).err().unwrap(),
        "module graph exceeds 128 files"
    );
    assert_eq!(modules::load(&entry).unwrap().files.len(), 129);
}

#[test]
fn trusted_and_restricted_sources_have_independent_limits() {
    use modules::{load_with_limits, ModuleLimits};
    let directory = Path::new("build/module-byte-limits");
    fs::create_dir_all(directory).unwrap();
    let entry = directory.join("entry.ink");
    let mut source = String::from("module main;\n");
    for i in 0..4 {
        let file = format!("dep{i}.ink");
        source.push_str(&format!("import \"{file}\" as dep{i};\n"));
        fs::write(directory.join(file), format!("module dep{i}; //{}", " ".repeat(1_000_001))).unwrap();
    }
    fs::write(&entry, &source).unwrap();
    assert_eq!(modules::load(&entry).unwrap().files.len(), 5);
    for limits in [
        ModuleLimits::RESTRICTED,
        ModuleLimits { total_bytes: 4_000_000, ..ModuleLimits::default() },
        ModuleLimits { tokens: 4, ..ModuleLimits::default() },
    ] {
        assert!(load_with_limits(&entry, limits).err().unwrap().contains("limit"));
    }
    // A duplicate import costs one file. The next byte over a closed budget fails.
    let source = "module main; import \"a.ink\" as one; import \"a.ink\" as two;";
    fs::write(&entry, source).unwrap();
    fs::write(directory.join("a.ink"), "module A;").unwrap();
    let mut exact = ModuleLimits { files:2, total_bytes:source.len()+9, ..ModuleLimits::default() };
    assert!(load_with_limits(&entry,exact).is_ok());
    exact.total_bytes -= 1;
    assert!(load_with_limits(&entry,exact).is_err());
}

#[test]
fn a_long_import_chain_uses_a_bounded_iterative_walk() {
    use modules::{load_from, ModuleLimits, Sources};
    use std::path::PathBuf;
    struct Chain;
    impl Sources for Chain {
        fn resolve(&self, _: Option<&Path>, name: &Path) -> Result<PathBuf,String> {
            Ok(name.to_owned())
        }
        fn read(&self, path: &Path, _:usize) -> Result<String,String> {
            let i:usize=path.to_str().unwrap().parse().unwrap();
            Ok(if i == 2000 { "module done;".into() }
                else { format!("module file{i}; import \"{}\" as next;", i+1) })
        }
    }
    let loaded = load_from("0",&Chain,ModuleLimits::default()).unwrap();
    assert_eq!(loaded.files.len(),2001);
    assert_eq!(loaded.files.last().unwrap().module,"done");
    assert!(load_from("",&Chain,ModuleLimits::default()).is_err());
}
