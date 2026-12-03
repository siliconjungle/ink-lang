use ink_core::{core::CheckedModule, syntax};

#[test]
fn declared_write_roots_do_not_grant_state_or_type_authority() {
    for source in [
        "module missing;change put()->u32 writes(Absent){Absent=1;return 1;}",
        "module table;state Rows:Table<u32,u32>=Table.empty();change put()->u32 writes(Rows){Rows=1;return 1;}",
        "module wrong;state Cell:u32=0;change put()->u32 writes(Cell){Cell=true;return 1;}",
        "module readonly;state Cell:u32=0;query put()->u32 writes(Cell){Cell=1;return 1;}",
        "module immutable;change put()->u32 writes(Local){let Local:u32=0;Local=1;return Local;}",
    ] {
        // The parser can identify a declared assignment before linking. The
        // ordinary elaborator/checker must reject invented or ill-typed roots.
        let surface = syntax::parse_surface(source, std::iter::empty()).unwrap();
        assert!(surface.elaborate().and_then(CheckedModule::from_source).is_err(),"{source}");
    }
}

#[test]
fn action_write_recognition_does_not_leak_into_a_later_pure_function() {
    let source = "module scope;change put()->u32 writes(Imported){Imported=1;return 1;}fn bad()->u32{Imported=2;return 2;}";
    assert!(syntax::parse_surface(source,std::iter::empty()).is_err());
}
