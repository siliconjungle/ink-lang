//! Explicit statically bound library bundles. Packets contain source paths and
//! endpoint names, never host modules, validators or executable commands.
use crate::{core::CheckedModule,LangResult};
use serde::Deserialize;
use std::{collections::{BTreeMap,BTreeSet},io::Read,path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet{schema:u32,libraries:Vec<Library>,links:Vec<Link>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Library{name:String,source:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Link{name:String,source:String,source_endpoint:ink_core::value_interfaces::Endpoint,
    target:String,target_function:String,target_parameter:usize}

pub fn emit(path:&Path,output:&Path)->LangResult<serde_json::Value>{
    let mut bytes=vec![];
    std::fs::File::open(path).map_err(|e|e.to_string())?.take(4_000_001).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>4_000_000{return Err("library packet byte budget".into());}
    let packet:Packet=serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
    if packet.schema!=1||packet.libraries.is_empty()||packet.libraries.len()>32||packet.links.len()>64{
        return Err("library packet schema/count budget".into());
    }
    let directory=path.parent().unwrap_or(Path::new("."));
    let mut names=BTreeMap::new();let mut modules=vec![];let mut total=0usize;
    for (index,library) in packet.libraries.iter().enumerate(){
        if library.name.is_empty()||library.name.len()>128||library.source.len()>4096||names.insert(library.name.as_str(),index).is_some(){
            return Err("library packet name/path".into());
        }
        let loaded=crate::modules::load(&directory.join(&library.source))?;
        let checked=CheckedModule::from_source(loaded.program)?;
        total=total.checked_add(checked.bytes()?.len()).ok_or("library packet source budget")?;
        if total>16_000_000{return Err("library packet source budget".into());}
        modules.push(checked);
    }
    let mut incoming=vec![vec![];modules.len()];let mut link_names=BTreeSet::new();
    for link in &packet.links{
        let source=*names.get(link.source.as_str()).ok_or("unknown source library")?;
        let target=*names.get(link.target.as_str()).ok_or("unknown target library")?;
        if source==target||link.name.is_empty()||link.name.len()>128||!link_names.insert((target,link.name.as_str())){
            return Err("library packet link name/self edge".into());
        }
        incoming[target].push((source,link));
    }
    let mut built=BTreeMap::new();
    while built.len()<modules.len(){
        let index=(0..modules.len()).find(|i|!built.contains_key(i)&&incoming[*i].iter().all(|(source,_)|built.contains_key(source)))
            .ok_or("library packet dependency cycle")?;
        let mut links=vec![];
        for (source,link) in &incoming[index]{
            let witness=ink_core::value_interfaces::check(&modules[*source],link.source_endpoint.clone(),&modules[index],&link.target_function,link.target_parameter)?;
            links.push(ink_lowering_js::LinkInput{name:link.name.clone(),witness,source:built.get(source).cloned().ok_or("library packet dependency")?});
        }
        built.insert(index,ink_lowering_js::lower_library(&modules[index],links)?);
    }
    let libraries=packet.libraries.iter().enumerate().map(|(index,library)|(library.name.clone(),built[&index].clone())).collect::<Vec<_>>();
    ink_runtime::emit_javascript_libraries(&libraries,output)
}
