//! Diagnostic replay is deliberately separate from admitting programs.
use ink_core::{
    check, diagnostics,
    syntax::{expression_ranges, parse_surface, Expr},
};

fn observed(text: &str, declaration: &str, expected: &str, which: usize, count: usize) {
    let program = parse_surface(text, []).unwrap().elaborate().unwrap();
    let error = check::check(&program).unwrap_err();
    let payload = serde_json::to_vec(&program).unwrap();
    assert!(diagnostics::locate(&program, "different error").is_none());
    for _ in 0..2 {
        let site = diagnostics::locate(&program, &error).expect(&error);
        assert_eq!(site.declaration, declaration);
        assert_eq!((site.occurrence, site.count), (which, count));
        let ranges = expression_ranges(text, [], site.term.clone()).unwrap();
        assert_eq!(&text[ranges[which].clone()], expected);
        assert_eq!(check::check(&program).unwrap_err(), error);
        assert_eq!(serde_json::to_vec(&program).unwrap(), payload);
    }
}

#[test]
fn tracks_a_whole_operand_argument_or_the_exact_repeated_occurrence() {
    observed(
        "module Test; fn f(x:u32)->Bool{return x+2;}",
        "f",
        "x+2",
        0,
        1,
    );
    observed("module Test; fn expect(x:Bool,y:u32)->u32{return y;} fn g()->u32{return expect(true,((true)));}","g","true",1,2);
    observed(
        "module Test; fn f(x:u32)->u32{let ok=true;let n=x+1;return false;}",
        "f",
        "false",
        0,
        1,
    );
    observed(
        "module Test; fn f()->u32{let n:Bool=7;return 9;}",
        "f",
        "7",
        0,
        1,
    );
    observed("module Test; fn f()->u32{return nope;}", "f", "nope", 0, 1);
    observed(
        "module Test; fn f()->u32{return 0x1_0000_0000;}",
        "f",
        "0x1_0000_0000",
        0,
        1,
    );
}

#[test]
fn tracks_query_change_event_and_keep_expressions() {
    observed(
        "module Test; query foo()->u32{return false;}",
        "foo",
        "false",
        0,
        1,
    );
    observed("module Test; event changed:u32; change update()->u32 emits(changed){emit changed(false);return 3;}","update","false",0,1);
    observed(
        "module Test; keep Cached:u32=false;",
        "Cached",
        "false",
        0,
        1,
    );
}

#[test]
fn concurrent_replays_cannot_share_a_site_or_prior_failure() {
    std::thread::scope(|scope| {
        for n in 0..8 {
            scope.spawn(move || {
                let name = format!("test{n}");
                let s = format!("module M; fn {name}()->u32{{return false;}}");
                observed(&s, &name, "false", 0, 1);
            });
        }
    });
    let ranges = expression_ranges(
        "module M; fn f()->Bool{return ((true));}",
        [],
        Expr::Bool(true),
    )
    .unwrap();
    assert_eq!(ranges.len(), 1);
}
