use ink_core::{bounds, core::CheckedModule, physical, planning, registry, syntax};
const SOURCE: &str = include_str!("fixtures/physical-capabilities.ink");
fn module() -> CheckedModule {
    CheckedModule::from_source(syntax::parse(SOURCE).unwrap()).unwrap()
}

#[test]
fn parameter_only_and_mixed_borrow_requests_recheck_every_site() {
    let m = module();
    let parameter = physical::parameter_read_site("guarded", "xs").unwrap();
    let mut p: physical::Plan = serde_json::from_value(serde_json::json!({
        "schema": 1, "semantics": physical::SEMANTICS,
        "input_core_sha256": m.identity().unwrap(), "borrow_reads": [&parameter],
    }))
    .unwrap();
    physical::check(&m, None, &p).unwrap();

    // A valid immutable formal cannot vouch for another parameter, a forged
    // expression, or a table row with a coincidentally identical identifier.
    p.borrow_rows = vec![parameter.clone()];
    assert!(physical::check(&m, None, &p).is_err());
    p.borrow_rows.clear();
    let expr = syntax::Expr::Var("xs".into());
    p.borrow_reads.push(physical::expression_read_site("guarded", &expr).unwrap());
    p.borrow_reads.sort();
    physical::check(&m, None, &p).unwrap();
    for bad in [
        physical::parameter_read_site("guarded", "i").unwrap(),
        physical::parameter_read_site("absent", "xs").unwrap(),
        physical::expression_read_site("absent", &expr).unwrap(),
        parameter,
    ] {
        let mut wrong = p.clone();
        wrong.borrow_reads.push(bad);
        wrong.borrow_reads.sort();
        assert!(physical::check(&m, None, &wrong).is_err());
    }
}

fn plan() -> physical::Plan {
    let p: planning::Package =
        serde_json::from_str(include_str!("fixtures/physical-capabilities.plan.json")).unwrap();
    let planning::Step::Physical(p) = p.steps.into_iter().next().unwrap() else {
        panic!()
    };
    p
}
fn republish(bundle: &mut registry::Bundle, old: &str, entry: registry::Entry) -> String {
    bundle.objects.remove(old);
    let id = registry::identity(&entry).unwrap();
    bundle.objects.insert(id.clone(), entry);
    for root in &mut bundle.roots {
        if root == old {
            *root = id.clone();
        }
    }
    bundle.roots.sort();
    let ids = bundle.objects.keys().cloned().collect::<Vec<_>>();
    bundle.snapshot.root =
        registry::identity(&serde_json::json!({"schema":1,"entries":ids})).unwrap();
    bundle.membership = ids
        .iter()
        .map(|i| {
            (
                i.clone(),
                registry::Membership {
                    entries: ids.clone(),
                    path: vec![],
                },
            )
        })
        .collect();
    id
}
#[test]
fn paged_columns_keep_the_codec_gate_and_reject_invalid_or_unimplemented_layouts() {
    let m = module();
    let mut p = plan();
    for column in &mut p.columns {
        column.packing.clear();
        column.page_size = Some(256);
    }
    physical::check(&m, None, &p).unwrap();
    for size in [0, 15, 17, 8192] {
        let mut invalid = p.clone();
        invalid.columns[0].page_size = Some(size);
        assert!(physical::check(&m, None, &invalid).is_err());
    }
    let mut missing = p;
    missing.columns[0].roundtrip = "0".repeat(64);
    assert!(physical::check(&m, None, &missing).is_err());
    let mut packed = plan();
    let column = packed.columns.iter_mut().find(|c| !c.packing.is_empty()).unwrap();
    column.page_size = Some(256);
    assert!(physical::check(&m, None, &packed).is_err());
}
#[test]
fn bounds_are_source_bound_and_false_rehashed_certificates_cannot_authorise_reads() {
    let m = module();
    let p = plan();
    let sealed = physical::check(&m, None, &p).unwrap();
    let goals = bounds::obligations(&m).unwrap();
    for name in ["guarded", "total", "buffer_guarded"] {
        let g = goals.iter().find(|g| g.site.function == name).unwrap();
        assert!(sealed.bounds().allows(name, &g.site.path));
    }
    for name in ["shadow", "wrap", "signed"] {
        let g = goals.iter().find(|g| g.site.function == name).unwrap();
        assert!(!sealed.bounds().allows(name, &g.site.path));
    }
    let mut stale = p.clone();
    stale.input_core_sha256 = "0".repeat(64);
    assert!(physical::check(&m, None, &stale).is_err());
    let bundle = &p.bounds.as_ref().unwrap().knowledge;
    let old = &bundle.roots[0];
    let mut entry = bundle.objects[old].clone();
    let false_goal = goals.iter().find(|g| g.site.function == "wrap").unwrap();
    entry.payload["site"] = serde_json::to_value(&false_goal.site).unwrap();
    entry.payload["obligation_sha256"] = registry::identity(false_goal).unwrap().into();
    let mut wrong = p.clone();
    republish(&mut wrong.bounds.as_mut().unwrap().knowledge, old, entry);
    assert!(physical::check(&m, None, &wrong).is_err());
    let mut entry = bundle.objects[old].clone();
    entry.payload["proof"]["steps"] = serde_json::json!([{"clause":[],"hints":[]}]);
    let mut wrong = p.clone();
    republish(&mut wrong.bounds.as_mut().unwrap().knowledge, old, entry);
    assert!(physical::check(&m, None, &wrong).is_err());
    let changed = CheckedModule::from_source(
        syntax::parse(&SOURCE.replace("xs.at_or(i,999)", "xs.at_or(i+1,999)")).unwrap(),
    )
    .unwrap();
    let mut wrong = p;
    wrong.input_core_sha256 = changed.identity().unwrap();
    assert!(physical::check(&changed, None, &wrong).is_err());
}
#[test]
fn codecs_are_fixed_to_source_shape_and_column_skips_need_real_equality() {
    let m = module();
    let p = plan();
    let checked = physical::check(&m, None, &p).unwrap();
    assert_eq!(
        checked
            .column_maps()
            .fields("particles", &[])
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from(["active".to_string(), "velocity".to_string()])
    );
    let mut wrong = p.clone();
    wrong.columns[0].record = "missing".into();
    assert!(physical::check(&m, None, &wrong).is_err());
    let mut wrong = p.clone();
    let l = wrong
        .columns
        .iter_mut()
        .find(|l| l.record == "Particle")
        .unwrap();
    l.packing.get_mut("velocity").unwrap().bits = 1;
    assert!(physical::check(&m, None, &wrong).is_err());
    let mut wrong = p.clone();
    let l = wrong
        .columns
        .iter_mut()
        .find(|l| l.record == "Particle")
        .unwrap();
    let old = l.roundtrip.clone();
    let mut entry = l.knowledge.objects[&old].clone();
    entry.payload["declaration"]["Theorem"]["proof"] = serde_json::json!({"Refl":{"Var":"rows"}});
    l.roundtrip = republish(&mut l.knowledge, &old, entry);
    assert!(physical::check(&m, None, &wrong).is_err());
    let goals = bounds::map_obligations(&m).unwrap();
    let false_goal = goals
        .iter()
        .find(|g| g.site.function == "particles" && g.field == "position")
        .unwrap();
    let bundle = &p.column_maps.as_ref().unwrap().knowledge;
    let old = &bundle.roots[0];
    let mut entry = bundle.objects[old].clone();
    entry.payload["site"] = serde_json::to_value(&false_goal.site).unwrap();
    entry.payload["field"] = "position".into();
    entry.payload["obligation_sha256"] = registry::identity(false_goal).unwrap().into();
    let mut wrong = p.clone();
    republish(
        &mut wrong.column_maps.as_mut().unwrap().knowledge,
        old,
        entry,
    );
    assert!(physical::check(&m, None, &wrong).is_err());
}
#[test]
fn carrier_fusion_composes_before_source_bound_physical_admission() {
    let m = module();
    let package: planning::Package =
        serde_json::from_str(include_str!("fixtures/composed-capabilities.plan.json")).unwrap();
    let selected = planning::check(&m, &package).unwrap();
    assert_eq!(selected.package().steps.len(), 2);
    let f = selected
        .module()
        .program()
        .functions
        .iter()
        .find(|f| f.name == "projected")
        .unwrap();
    let syntax::Expr::Method(xs, _, _) = &f.body else {
        panic!()
    };
    assert!(matches!(xs.as_ref(), syntax::Expr::Var(_)));
    let f = selected
        .module()
        .program()
        .functions
        .iter()
        .find(|f| f.name == "reduced")
        .unwrap();
    let syntax::Expr::Call(_, xs) = &f.body else {
        panic!()
    };
    assert!(matches!(&xs[0], syntax::Expr::Var(_)));
    let mut stale = package;
    let planning::Step::Physical(p) = &mut stale.steps[1] else {
        panic!()
    };
    *p = plan();
    assert!(planning::check(&m, &stale).is_err());
}
