use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub textures: Vec<Texture>,
    pub passes: Vec<Pass>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expansions: Vec<Expansion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Box<Frame>>,
}

/// Eligible offscreen pass counts and the earliest pass that reads each
/// uploaded buffer or uniform word. Generated only from checked entries.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Retention {
    pub cuts: Vec<usize>,
    pub inputs: Vec<(String, usize)>,
    pub uniforms: Vec<(String, Vec<(u32, usize)>)>,
}

impl Retention {
    /// Compare the actual upload bits, including signed zero and padding.
    /// A missing word must prevent reuse both now and when it reappears.
    #[allow(dead_code)]
    pub fn prefix(
        &self,
        mut first: usize,
        previous: &mut Vec<Option<u32>>,
        words: &std::collections::BTreeMap<String, Vec<u32>>,
    ) -> usize {
        let mut cursor = 0;
        for (name, fields) in &self.uniforms {
            let buffer = words.get(name);
            for &(word, pass) in fields {
                let current = buffer.and_then(|v| v.get(word as usize)).copied();
                if current.is_none() || previous.get(cursor) != Some(&current) {
                    first = first.min(pass);
                }
                if let Some(slot) = previous.get_mut(cursor) {
                    *slot = current;
                } else {
                    previous.push(current);
                }
                cursor += 1;
            }
        }
        self.cuts.iter().rev().copied().find(|n| *n <= first).unwrap_or(0)
    }
}

/// Compiler-derived cache replacing one uploaded array for the draw.
/// Inputs always refer to the original application buffers.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Expansion {
    pub kernel: String,
    pub source: String,
    pub capacity: u32,
    pub stride: u32,
    pub workgroup: u32,
    pub write: u32,
    pub inputs: Vec<(u32, String)>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Texture {
    pub name: String,
    pub scale: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_scale: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<PixelSize>,
    pub format: TextureFormat,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PixelSize {
    pub width: u32,
    pub height: u32,
}

// Keep absolute and relative targets distinct even when resizing happens
// to give them identical pixel dimensions.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Extent {
    Relative([u32; 2]),
    Fixed([u32; 2]),
}

impl Texture {
    pub fn extent(&self) -> Extent {
        match self.size {
            Some(size) => Extent::Fixed([size.width, size.height]),
            None => Extent::Relative([self.scale, self.height_scale.unwrap_or(self.scale)]),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum TextureFormat {
    Rgba8Unorm,
    Rgba16Float,
    /// Prefer half precision. Clients explicitly allow UNORM8 on WebGL2.
    Rgba16FloatOr8Unorm,
    /// A word read with textureLoad. Its clear value is a raw u32.
    R32Uint,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pass {
    pub vertex: String,
    pub fragment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepare: Option<InstanceStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quad_vertex: Option<String>,
    pub topology: Topology,
    pub blend: bool,
    pub attachments: Vec<Attachment>,
    pub bindings: Vec<Binding>,
    pub draw: Draw,
    #[serde(default, skip_serializing_if = "Depth::disabled")]
    pub depth: Depth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Viewport>,
}

impl Pass {
    /// An opt-in depth-clearing, opaque strip whose triangles can run last.
    pub fn backdrop(&self) -> bool {
        self.quad_vertex.as_deref().is_some_and(|name| name.starts_with("backdrop_"))
    }
}

/// Derived by the shader checker from the paired entry points. Never
/// supplied by the application frame description.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceStage {
    pub kernel: String,
    pub entry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<FragmentVariant>,
    pub workgroup: u32,
    pub capacity: u32,
    pub stride: u32,
    pub write: u32,
    pub output: PreparedOutput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<u32>,
    pub raster_storage: u32,
    pub inputs: Vec<u32>,
    pub draw_inputs: Vec<u32>,
}

/// A second fragment entry may omit work under a checked, fixed set of
/// tests on the current uploads. Count-only hosts keep the primary entry.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FragmentVariant {
    pub entry: String,
    pub inputs: Vec<u32>,
    pub tests: Vec<WordTest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<FragmentSpan>,
}

/// An optional further specialization within an indexed fast draw.
/// The tested word is relative to the first instance of the entire draw.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FragmentSpan {
    pub entry: String,
    pub test: WordTest,
}

impl FragmentSpan {
    #[allow(dead_code)]
    pub fn runs<'a>(&'a self, count: u32, read: impl Fn(&str, usize) -> Option<u32> + 'a)
        -> impl Iterator<Item = (std::ops::Range<u32>, bool)> + 'a
    {
        let test = &self.test;
        let selected = move |i: u32| test.word.checked_add(i)
            .and_then(|j| read(&test.source, j as usize))
            .is_some_and(|word| word & test.mask == test.expected);
        let mut next = 0;
        std::iter::from_fn(move || {
            if next == count { return None; }
            let start = next;
            let active = selected(start);
            next += 1;
            while next < count && selected(next) == active { next += 1; }
            Some((start..next, active))
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WordTest {
    pub source: String,
    pub word: u32,
    pub mask: u32,
    pub expected: u32,
}

impl FragmentVariant {
    #[allow(dead_code)] // Shared schema, evaluated by hosts with uploaded words.
    pub fn matches(&self, read: impl Fn(&str, usize) -> Option<u32>) -> bool {
        !self.tests.is_empty() && self.tests.iter().all(|test| {
            read(&test.source, test.word as usize).is_some_and(|v| v & test.mask == test.expected)
        })
    }
}

/// Attribute and cached fragment variants name the read-only binding.
/// Hardware indices have no shader read binding.
#[derive(Clone, Copy, Deserialize, Serialize)]
pub enum PreparedOutput {
    Vertex(u32),
    Indices,
    Fragment(u32),
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Depth {
    #[default]
    Disabled,
    Clear,
    Write,
    Test,
}

impl Depth {
    pub fn disabled(&self) -> bool {
        matches!(self, Self::Disabled)
    }
}

/// Integer multiples of the output width and height.
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Viewport {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Deserialize, Serialize)]
pub enum Topology {
    Triangles,
    TriangleStrip,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attachment {
    pub target: String,
    pub rgba: u32,
    pub clear_parameter: Option<String>,
    pub load: bool,
}

#[derive(PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub slot: u32,
    pub source: String,
    pub resource: Resource,
    pub vertex: bool,
    pub fragment: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Resource {
    Uniform,
    ReadOnlyStorage,
    FloatTexture,
    UintTexture,
}

impl Resource {
    pub fn is_texture(self) -> bool {
        matches!(self, Self::FloatTexture | Self::UintTexture)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draw {
    pub vertices: u32,
    pub instances: u32,
    pub packed_count: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index16: Option<String>,
}

pub const MAX_INDEXED16_WORDS: usize = 1 + 5 * 4096;

/// Packet format [draws, (index count, instances, first index, base vertex, 0)*].
/// Counts use u16 elements, while storage sizes are expressed in u32 words.
/// Keep the budget across all rows so one packet cannot amplify a legal draw.
#[allow(dead_code)] // Also compiled as part of the standalone frame schema.
pub fn validate_indexed16(words: &[u32], index_words: u64) -> Result<(), String> {
    let count = *words.first().ok_or("missing indexed draw header")? as usize;
    if count > (MAX_INDEXED16_WORDS - 1) / 5 || words.len() < 1 + 5 * count {
        return Err("invalid indexed draw packet length".into());
    }
    let mut remaining = 67_108_864u64;
    for row in words[1..1 + 5 * count].chunks_exact(5) {
        let end = u64::from(row[2]) + u64::from(row[0]);
        if row[0] == 0 || row[0] % 3 != 0 || row[1] == 0 || row[4] != 0
            || row[3] > i32::MAX as u32 - u16::MAX as u32
            || end > index_words.saturating_mul(2) || end > u64::from(u32::MAX)
        {
            return Err("invalid indexed triangle draw".into());
        }
        remaining = remaining.checked_sub(u64::from(row[0]) * u64::from(row[1]))
            .ok_or("application draw exceeds vertex budget")?;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn indexed_draws_check_the_whole_packet_before_submission() {
    assert!(validate_indexed16(&[0], 0).is_ok());
    assert!(validate_indexed16(&[1, 3, 2, 1, 2_147_418_112, 0], 2).is_ok());
    for invalid in [
        &[][..], &[1, 3, 1, 0, 0], &[4097],
        &[1, 3, 1, 2, 0, 0], &[1, 4, 1, 0, 0, 0],
        &[1, 0, 1, 0, 0, 0], &[1, 3, 0, 0, 0, 0],
        &[1, 3, 1, 0, 2_147_418_113, 0], &[1, 3, 1, 0, 0, 1],
        &[2, 3, 20_000_000, 0, 0, 0, 3, 3_000_000, 0, 0, 0],
    ] {
        assert!(validate_indexed16(invalid, 2).is_err(), "{invalid:?}");
    }
}
