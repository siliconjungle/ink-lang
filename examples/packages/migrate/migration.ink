module Migrations;
record Before { value:u32, }
record After { total:u32, archived:Bool, }
fn upgrade(old:Before)->After {
    return After{total:old.value,archived:false};
}
