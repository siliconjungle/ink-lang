//! Exact closed data images. Evaluation checks finite values, not general laws.
//! Recipes, search and profitability remain outside the semantic core.
use crate::{analysis, check, core::{CheckedModule, Expr, Type}, eval, LangResult};
use std::collections::{BTreeMap, BTreeSet};

pub struct Request {
    pub function: String,
    /// Immediate-child indices from the core term visitor.
    pub path: Vec<usize>,
    pub generator: CheckedModule,
    pub entry: String,
}

#[derive(serde::Serialize)]
pub struct Subject {
    pub function: String,
    pub path: Vec<usize>,
    pub words: Vec<u32>,
}

/// Bounded discovery of supported finite literal sites. Exported subjects are
/// proposal inputs; `check` independently reconstructs every admitted site.
pub fn subjects(module: &CheckedModule) -> LangResult<Vec<Subject>> {
    stateless(module)?;
    let mut result = vec![];
    let mut work = 0usize;
    let mut words = 0usize;
    for function in &module.program().functions {
        work += analysis::node_count(&function.body, 65_536usize.saturating_sub(work))
            .ok_or("data image discovery work budget")?;
        let paths = analysis::paths(&function.body);
        let mut error = None;
        analysis::typed_walk_context(module.program(), function, |node, env, context| {
            if error.is_some() { return; }
            if let Expr::Call(name, values) = node {
                if name == "list" && values.iter().all(|v| matches!(v, Expr::Num(n) if *n <= u32::MAX as u64)) {
                    match check::infer_context(node, env, module.program(), context) {
                        Ok(Type::List(t)) if *t == Type::U32 => {
                            words += values.len();
                            if result.len() >= 64 || words > 1_048_576 {
                                error = Some("data image discovery site/word budget".to_string());
                            } else {
                                result.push(Subject { function: function.name.clone(),
                                    path: paths[&(node as *const Expr as usize)].clone(),
                                    words: values.iter().map(|v| if let Expr::Num(n) = v {*n as u32} else {unreachable!()}).collect() });
                            }
                        }
                        Err(e) => error = Some(e),
                        _ => (),
                    }
                }
            }
        })?;
        if let Some(error) = error { return Err(error); }
    }
    Ok(result)
}

pub struct Image {
    function: String,
    path: Vec<usize>,
    generator: CheckedModule,
    entry: String,
}
impl Image {
    pub fn generator(&self) -> &CheckedModule { &self.generator }
    pub fn entry(&self) -> &str { &self.entry }
}

/// Not deserializable: every construction replays the complete finite check.
pub struct CheckedImages {
    source: Vec<u8>,
    images: Vec<Image>,
}
impl CheckedImages {
    pub fn images(&self) -> &[Image] { &self.images }

    /// Bind borrowed nodes only for this exact checked source image. Comparing
    /// complete bytes also prevents an identity supplied by a producer from
    /// authorizing a different source. Node addresses do not escape emission.
    pub fn sites(&self, module: &CheckedModule) -> LangResult<BTreeMap<usize, usize>> {
        if module.bytes()? != self.source { return Err("data image source mismatch".into()); }
        self.images.iter().enumerate().map(|(index, image)| {
            let function = module.program().functions.iter().find(|f| f.name == image.function)
                .ok_or("data image function")?;
            let expression = at(&function.body, &image.path)?;
            Ok((expression as *const Expr as usize, index))
        }).collect()
    }
}

fn at<'a>(mut expression: &'a Expr, path: &[usize]) -> LangResult<&'a Expr> {
    if path.len() > 64 { return Err("data image path budget".into()); }
    for index in path {
        expression = *analysis::children(expression).get(*index).ok_or("data image path")?;
    }
    Ok(expression)
}

fn stateless(module: &CheckedModule) -> LangResult<()> {
    let p = module.program();
    if !p.states.is_empty() || !p.keeps.is_empty() || !p.actions.is_empty() || !p.events.is_empty() {
        return Err("data images exclude stateful modules".into());
    }
    Ok(())
}

/// Initial explicit domain: pure modules, literal List<u32> sites and closed
/// ordinary generators returning that exact type. Unsupported shapes reject.
/// One shared fuel/word budget bounds all images, including failed proposals.
pub fn check(module: &CheckedModule, requests: Vec<Request>, mut fuel: u64) -> LangResult<CheckedImages> {
    stateless(module)?;
    if requests.is_empty() || requests.len() > 64 || fuel == 0 || fuel > 10_000_000 {
        return Err("data image checking budget".into());
    }
    let source = module.bytes()?;
    if source.len() > 16_000_000 { return Err("data image source byte budget".into()); }
    let mut images = vec![];
    let mut sites = BTreeSet::new();
    let mut words = 0usize;
    let mut generator_bytes = 0usize;
    let mut typed_work = 0usize;
    let expected_type = Type::List(Box::new(Type::U32));
    for request in requests {
        if !sites.insert((request.function.clone(), request.path.clone())) {
            return Err("duplicate data image site".into());
        }
        let function = module.program().functions.iter().find(|f| f.name == request.function)
            .ok_or("data image function")?;
        typed_work += analysis::node_count(&function.body, 65_536usize.saturating_sub(typed_work))
            .ok_or("data image typed work budget")?;
        let expression = at(&function.body, &request.path)?;
        let Expr::Call(name, values) = expression else { return Err("data image requires a literal list".into()); };
        if name != "list" || values.iter().any(|v| !matches!(v, Expr::Num(n) if *n <= u32::MAX as u64)) {
            return Err("data image requires literal u32 elements".into());
        }
        words = words.checked_add(values.len()).ok_or("data image word budget")?;
        if words > 1_048_576 { return Err("data image word budget".into()); }
        let mut site_type = None;
        analysis::typed_walk_context(module.program(), function, |node, env, context| {
            if std::ptr::eq(node, expression) {
                site_type = Some(check::infer_context(node, env, module.program(), context));
            }
        })?;
        if site_type.ok_or("data image typed site missing")?? != expected_type {
            return Err("data image requires List<u32>".into());
        }
        stateless(&request.generator)?;
        let generator = request.generator.program();
        let size = request.generator.bytes()?.len();
        generator_bytes = generator_bytes.checked_add(size).ok_or("data image generator budget")?;
        if size > 1_000_000 || generator_bytes > 4_000_000 || generator.functions.len() > 64 {
            return Err("data image generator budget".into());
        }
        let entry = generator.functions.iter().find(|f| f.name == request.entry).ok_or("data image generator entry")?;
        if !entry.params.is_empty() || entry.result != expected_type {
            return Err("data image requires closed List<u32> generator".into());
        }
        let result = eval::call_checked(&request.generator, &request.entry, vec![], &mut fuel)?;
        let eval::Value::List(generated) = result else { return Err("data image generator result".into()); };
        if generated.len() != values.len() || generated.iter().zip(values).any(|(actual, expected)| {
            !matches!((actual, expected), (eval::Value::U32(a), Expr::Num(b)) if u64::from(*a) == *b)
        }) {
            return Err("data image complete value mismatch".into());
        }
        images.push(Image { function: request.function, path: request.path,
            generator: request.generator, entry: request.entry });
    }
    Ok(CheckedImages { source, images })
}
