//! A one-line header precedes an ordinary generation checkpoint. Only the
//! digest supplied separately by the trusted caller authenticates the pair.
use super::*;
use sha2::{Digest, Sha256};

pub(crate) const FILE_LIMIT: usize = 48 << 20;
const JOB_LIMIT: usize = 24 << 20;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Header {
    format: u32,
    graph_sha256: String,
    pending: Option<Pending>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    request_sha256: String,
    evicted: Vec<Identity>,
}

pub(super) struct Run {
    pub field: Field,
    pub job: Job,
    pub evicted: Vec<Identity>,
}
impl Run {
    pub(super) fn start(
        plan: Plan,
        stages: Vec<Stage>,
        algorithms: &Algorithms,
        resume: Option<(&[u8], &str)>,
        graph: &str,
        request: &str,
    ) -> Result<Self> {
        let mut field = if let Some((data, expected)) = resume {
            if data.len() > FILE_LIMIT || hex_digest(data) != expected {
                return Err("generation file digest mismatch".into());
            }
            let (header, body) = data.split_at(
                data.iter()
                    .position(|&b| b == b'\n')
                    .ok_or("invalid generation file")?
                    + 1,
            );
            let header: Header = serde_json::from_slice(header).map_err(|e| e.to_string())?;
            if header.format != 1 || header.graph_sha256 != graph {
                return Err("generation graph changed, start a fresh field".into());
            }
            let (field, job) = Job::resume(
                body,
                &Sha256::digest(body).into(),
                JOB_LIMIT,
                LIMITS,
                algorithms,
            )?;
            if let Some(pending) = header.pending {
                if pending.request_sha256 != request
                    || pending.evicted.len() > LIMITS.cells * LIMITS.rows_per_cell
                {
                    return Err("finish the pending generation request before editing".into());
                }
                return Ok(Self {
                    field,
                    job,
                    evicted: pending.evicted,
                });
            }
            if field.pending() != 0 {
                return Err("unexpected unfinished generation work".into());
            }
            field
        } else {
            if plan.demand.is_none() {
                return Err("new generation field needs a demand window".into());
            }
            Field::new(plan.seed, plan.sources, stages, LIMITS)?
        };
        let mut seen = BTreeSet::new();
        for edit in plan.writes {
            let address = Address {
                layer: edit.layer,
                cell: edit.cell,
            };
            if !seen.insert(address) {
                return Err("duplicate authored cell".into());
            }
            field.write(address, edit.rows)?;
        }
        let evicted = if let Some(windows) = plan.demand {
            let windows: Vec<_> = windows.iter().map(|w| (w.layer, w.region())).collect();
            field.demand(&windows)?
        } else {
            Vec::new()
        };
        for window in plan.invalidate {
            field.invalidate(window.layer, window.region())?;
        }
        let job = field.start();
        Ok(Self {
            field,
            job,
            evicted,
        })
    }
}

pub(super) fn encode(
    field: &Field,
    job: &Job,
    graph: String,
    pending: Option<(String, Vec<Identity>)>,
) -> Result<Vec<u8>> {
    let pending = pending.map(|(request_sha256, evicted)| Pending {
        request_sha256,
        evicted,
    });
    let header = Header {
        format: 1,
        graph_sha256: graph,
        pending,
    };
    let mut data = serde_json::to_vec(&header).map_err(|e| e.to_string())?;
    data.push(b'\n');
    let checkpoint = job.checkpoint(field, JOB_LIMIT)?;
    if data.len() + checkpoint.bytes.len() > FILE_LIMIT {
        return Err("generation file exceeds host limit".into());
    }
    data.extend_from_slice(&checkpoint.bytes);
    Ok(data)
}

pub(super) fn hex_digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
