//! What operators do with `ranvier-inspector`.

use crate::{BoxError, Entry, Log, Recorded, Search};
use ranvier_inspector::{Asked, Auditor, Look, Proof, Written};

/// Every request that changes something has two entries with the same `request`: one without
/// an outcome before it is done, and one with `done`, `proposed`, `forbidden`, `refused` or
/// `failed`.
impl Auditor for Log {
    async fn record(&self, asked: &Asked) -> Result<(), BoxError> {
        let mut entry = Entry::new(&asked.by, format!("inspector.{}", asked.what))
            .on(&asked.target)
            .request(&asked.request);
        if let Some(tenant) = &asked.tenant {
            entry = entry.tenant(tenant);
        }
        if let Some(reason) = &asked.reason {
            entry = entry.because(reason);
        }
        if !asked.detail.is_null() {
            entry = entry.detail(asked.detail.clone());
        }
        if let Some(status) = asked.status {
            entry = entry.outcome(match status {
                200..300 if asked.is_proposed => "proposed",
                200..300 => "done",
                403 => "forbidden",
                400..500 => "refused",
                _ => "failed",
            });
        }
        Ok(self.write(entry).await?)
    }

    async fn find(&self, look: &Look) -> Result<Option<Vec<Written>>, BoxError> {
        let search = Search {
            target: look.target.clone(),
            subject: look.subject.clone(),
            tenant: look.tenant.clone(),
            what: look.what.clone(),
            request: look.request.clone(),
            before: look.before,
            limit: look.limit,
        };
        let found = self.search(&search).await?;
        Ok(Some(found.into_iter().map(written).collect()))
    }

    async fn check(&self) -> Result<Option<Proof>, BoxError> {
        let checked = Log::check(self, &[]).await?;
        let mut proof = Proof::default();
        proof.entries = checked.entries;
        proof.archived_to = checked.archived_to;
        proof.open = checked.open;
        proof.open_since = checked.open_since;
        proof.broken = checked.broken.iter().map(ToString::to_string).collect();
        Ok(Some(proof))
    }
}

fn written(it: Recorded) -> Written {
    let mut written = Written::default();
    written.id = it.id;
    written.at = it.at;
    written.what = it.what;
    written.target = it.target;
    written.subject = it.subject;
    written.via = it.via;
    written.agent = it.agent;
    written.tenant = it.tenant;
    written.reason = it.reason;
    written.outcome = it.outcome;
    written.request = it.request;
    let detail = it
        .detail
        .map(|detail| serde_json::from_str(&detail).unwrap_or(serde_json::Value::String(detail)));
    written.detail = detail.unwrap_or_default();
    written.is_sealed = it.seal.is_some();
    written
}
