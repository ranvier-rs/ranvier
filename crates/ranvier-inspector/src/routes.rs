//! What there is to ask.

use crate::Inspector;
use crate::asking::{Decides, Proposes, Sees};
use crate::audit::{AnyAuditor, Audited, Look, Written};
use crate::seen::{
    About, Acted, AuditCheck, AuditEntry, AuditSought, Became, Check, Decided, Definition, Event,
    Execution, Explanation, NewMode, Runner, Schedule, Sought, Stored, Why, You,
};
use ranvier::{ActError, Filter, Store, StoreError};
use ranvier_http::http::{HeaderMap, HeaderValue, header};
use ranvier_http::{
    Json, NoContent, OwnSite, Page, PageQuery, Path, Problem, Query, Route, Routes, SafeHeaders,
    State, TimeLimit,
};
use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

type Answer<T> = Result<T, Problem>;

pub(crate) fn routes<S: Store>() -> Routes<Inspector<S>> {
    let route = |id: &str, path: &str, summary: &str| Route::new(path).id(id).summary(summary);
    let one = |id: &str, path: &str, summary: &str| {
        route(id, path, summary).refuses(404, "there is none, or not for you")
    };
    // What the store refuses because of how the execution stands.
    let change = |id: &str, path: &str, summary: &str| {
        one(id, path, summary).refuses(409, "this cannot be done as it stands")
    };

    let version_1 = Routes::new()
        .get(
            route("listExecutions", "/executions", "Executions by their ids"),
            list,
        )
        .get(
            one(
                "getExecution",
                "/executions/{id}",
                "Where it stands, and what can be done",
            ),
            explain,
        )
        .get(
            one(
                "getHistory",
                "/executions/{id}/history",
                "What has happened to it",
            ),
            history,
        )
        .get(
            one(
                "getDefinition",
                "/executions/{id}/definition",
                "The steps it goes through",
            ),
            definition,
        )
        .post(
            change("act", "/executions/{id}/actions", "Decide about it"),
            act,
        )
        .post(
            change("cancel", "/executions/{id}/cancel", "Undo it"),
            cancel,
        )
        .post(
            change("pause", "/executions/{id}/pause", "Begin no more steps"),
            pause,
        )
        .post(
            change("resume", "/executions/{id}/resume", "Go on after a pause"),
            resume,
        )
        .get(route("getStore", "/store", "What the store takes"), store)
        .put(
            route("setMode", "/store/mode", "Take nothing new, or everything")
                .refuses(409, "there is no reason"),
            set_mode,
        )
        .get(
            route("listSchedules", "/schedules", "What starts by itself"),
            schedules,
        )
        .post(
            change(
                "holdSchedule",
                "/schedules/{name}/hold",
                "Start no more of it",
            ),
            hold,
        )
        .post(
            change(
                "releaseSchedule",
                "/schedules/{name}/release",
                "Start it again",
            ),
            release,
        )
        .delete(
            change(
                "deleteSchedule",
                "/schedules/{name}",
                "Forget one without a runner",
            ),
            delete_schedule,
        )
        .get(
            route("listRunners", "/runners", "Who does the work"),
            runners,
        )
        .get(
            route("listAudit", "/audit", "What people did, the last first")
                .refuses(404, "this server has no audit log to look at"),
            list_audit,
        )
        .get(
            route("listPlans", "/plans", "The definitions of these runners"),
            plans,
        );
    let check_all = one(
        "check",
        "/check",
        "Which executions this process cannot go on with",
    );
    let about = route("about", "/", "What this server is, and who you are");
    let quick = Routes::new()
        .get(about, tell_about)
        .get(Route::new("/metrics").internal(), metrics)
        .nest("/v1", version_1)
        .policy(TimeLimit(Duration::from_secs(30)))
        // Around who may ask, because who may not is written down as well.
        .policy(Audited)
        .require::<Sees<S>>();
    let check_log = one(
        "checkAudit",
        "/audit/check",
        "Whether the audit log is as it was written",
    );
    // They read every execution that has not ended, and every entry.
    let version_1 = Routes::new().get(check_all, check);
    let slow = Routes::new()
        .nest("/v1", version_1.get(check_log, check_audit))
        .require::<Sees<S>>()
        .policy(TimeLimit(Duration::from_secs(300)));
    Routes::new()
        .get(Route::new("/healthz").internal(), async || NoContent)
        .nest("/", quick)
        .nest("/", slow)
        .policy(SafeHeaders::new())
        .policy(OwnSite::only())
}

pub(crate) fn of_store(error: StoreError) -> Problem {
    match error {
        StoreError::NotFound => Problem::new(404, "there is none, or not for you"),
        StoreError::Unavailable => Problem::new(503, "the store does not answer"),
        error => {
            // It may be about the database, which is nothing for the other side.
            tracing::error!(%error, "the store cannot be read");
            Problem::new(500, "the store cannot be read; the log says why")
        }
    }
}

fn refused(error: ActError) -> Problem {
    let why = error.to_string();
    match error {
        ActError::Stale { revision, .. } => Problem::new(409, why)
            .kind("/problems/stale")
            .with("revision", revision),
        ActError::NotApplicable(_) => Problem::new(409, why).kind("/problems/not-applicable"),
        ActError::Forbidden => Problem::new(403, why),
        ActError::Busy => Problem::new(503, why).kind("/problems/busy"),
        ActError::Store(error) => of_store(error),
        _ => Problem::new(500, why),
    }
}

fn whole<T, U: From<T>>(all: Vec<T>) -> Json<Page<U>> {
    Json(Page {
        items: all.into_iter().map(U::from).collect(),
        next: None,
    })
}

async fn tell_about<S: Store>(asks: Sees<S>) -> Json<About> {
    let may_approve = asks.may_approve();
    let caller = asks.caller;
    Json(About {
        name: "ranvier-inspector",
        version: env!("CARGO_PKG_VERSION"),
        apis: vec!["v1"],
        you: You {
            via: caller.via().map(ToOwned::to_owned),
            subject: caller.subject,
            agent: caller.agent,
            tenant: caller.tenant,
            roles: caller.roles,
            may_approve,
        },
    })
}

async fn metrics<S: Store>(
    asks: Sees<S>,
    State(inspector): State<Inspector<S>>,
) -> Answer<(HeaderMap, String)> {
    if asks.caller.tenant.is_some() {
        return Err(Problem::new(403, "only for whoever sees all tenants"));
    }
    let metrics = inspector.metrics.as_ref();
    let metrics = metrics.ok_or_else(|| Problem::new(404, "this server has no metrics"))?;
    let kind = HeaderValue::from_static("text/plain; version=0.0.4; charset=utf-8");
    let headers = HeaderMap::from_iter([(header::CONTENT_TYPE, kind)]);
    Ok((headers, metrics()))
}

async fn list<S: Store>(
    asks: Sees<S>,
    Query(sought): Query<Sought>,
    page: PageQuery,
) -> Answer<Json<Page<Execution>>> {
    let filter = Filter {
        workflow: sought.workflow,
        state: sought.state.map(Into::into),
        tenant: sought.tenant,
        parent: sought.parent,
        unfinished: sought.unfinished,
        unchanged_for: sought.unchanged_for.map(Duration::from_secs),
        after: page.after.unwrap_or_default(),
        limit: page.limit as usize,
    };
    let list = asks.client.list(&filter).await.map_err(of_store)?;
    Ok(Json(Page {
        items: list.executions.into_iter().map(Execution::from).collect(),
        next: list.next,
    }))
}

async fn explain<S: Store>(asks: Sees<S>, Path(id): Path<String>) -> Answer<Json<Explanation>> {
    let explanation = asks.client.explain(&id).await.map_err(of_store)?;
    Ok(Json(Explanation::of(explanation, asks.is_operator())))
}

async fn history<S: Store>(
    asks: Sees<S>,
    Path(id): Path<String>,
    page: PageQuery,
) -> Answer<Json<Page<Event>>> {
    let before = page.after.map_or(Ok(0), |after| after.parse());
    let before: usize = before.map_err(|_| Problem::new(400, "`after` is no `next` of a page"))?;
    let events = asks.client.history(&id).await.map_err(of_store)?;
    let end = before.saturating_add(page.limit as usize);
    let next = (end < events.len()).then(|| end.to_string());
    let events = events.into_iter().skip(before).take(page.limit as usize);
    Ok(Json(Page {
        items: events.map(Event::from).collect(),
        next,
    }))
}

async fn definition<S: Store>(asks: Sees<S>, Path(id): Path<String>) -> Answer<Json<Definition>> {
    let definition = asks.client.definition(&id).await.map_err(of_store)?;
    Ok(Json(definition.into()))
}

async fn act<S: Store>(
    Proposes(client): Proposes<S>,
    Path(id): Path<String>,
    Json(decided): Json<Decided>,
) -> Answer<Acted> {
    let Decided {
        revision,
        action,
        reason,
    } = decided;
    let acted = client.act(&id, revision, action.into(), &reason).await;
    Ok(match acted.map_err(refused)? {
        ranvier::Acted::Applied { revision, .. } => Acted {
            outcome: Became::Applied,
            revision,
        },
        ranvier::Acted::Proposed { revision, .. } => Acted {
            outcome: Became::Proposed,
            revision,
        },
        _ => return Err(Problem::new(500, "something else came of it")),
    })
}

async fn cancel<S: Store>(
    Decides(client): Decides<S>,
    Path(id): Path<String>,
) -> Answer<NoContent> {
    client.cancel(&id).await.map_err(refused)?;
    Ok(NoContent)
}

async fn pause<S: Store>(Decides(client): Decides<S>, Path(id): Path<String>) -> Answer<NoContent> {
    client.pause(&id).await.map_err(refused)?;
    Ok(NoContent)
}

async fn resume<S: Store>(
    Decides(client): Decides<S>,
    Path(id): Path<String>,
) -> Answer<NoContent> {
    client.resume(&id).await.map_err(refused)?;
    Ok(NoContent)
}

async fn store<S: Store>(asks: Sees<S>) -> Answer<Json<Stored>> {
    let setting = asks.client.mode().await.map_err(of_store)?;
    let open = Filter {
        unfinished: true,
        limit: 1,
        ..Filter::default()
    };
    let open = asks.client.list(&open).await.map_err(of_store)?;
    Ok(Json(Stored {
        mode: setting.mode,
        by: setting.by.map(Into::into),
        reason: setting.reason,
        at: setting.at.map(Into::into),
        requires_encryption: setting.requires_encryption,
        is_done: open.executions.is_empty(),
    }))
}

async fn set_mode<S: Store>(
    Decides(client): Decides<S>,
    Json(NewMode { mode, reason }): Json<NewMode>,
) -> Answer<NoContent> {
    let set = client.set_mode(mode.into(), &reason).await;
    set.map_err(refused)?;
    Ok(NoContent)
}

async fn schedules<S: Store>(asks: Sees<S>) -> Answer<Json<Page<Schedule>>> {
    Ok(whole(asks.client.schedules().await.map_err(of_store)?))
}

async fn hold<S: Store>(
    Decides(client): Decides<S>,
    Path(name): Path<String>,
    Json(Why { reason }): Json<Why>,
) -> Answer<NoContent> {
    let held = client.hold_schedule(&name, &reason).await;
    held.map_err(refused)?;
    Ok(NoContent)
}

async fn release<S: Store>(
    Decides(client): Decides<S>,
    Path(name): Path<String>,
) -> Answer<NoContent> {
    client.release_schedule(&name).await.map_err(refused)?;
    Ok(NoContent)
}

async fn delete_schedule<S: Store>(
    Decides(client): Decides<S>,
    Path(name): Path<String>,
) -> Answer<NoContent> {
    client.delete_schedule(&name).await.map_err(refused)?;
    Ok(NoContent)
}

async fn runners<S: Store>(asks: Sees<S>) -> Answer<Json<Page<Runner>>> {
    Ok(whole(asks.client.runners().await.map_err(of_store)?))
}

async fn plans<S: Store>(asks: Sees<S>) -> Answer<Json<Page<Definition>>> {
    let runners = asks.client.runners().await.map_err(of_store)?;
    let all = runners.into_iter().flat_map(|runner| runner.definitions);
    let all = all.map(|it| ((it.workflow.clone(), it.fingerprint.clone()), it));
    let all: BTreeMap<_, _> = all.collect();
    Ok(whole(all.into_values().collect()))
}

/// The log, for whoever may see it. It says who may not do what.
fn log<'a, S: Store>(
    asks: &Sees<S>,
    inspector: &'a Inspector<S>,
) -> Answer<&'a Arc<dyn AnyAuditor>> {
    if !asks.is_operator() {
        return Err(Problem::new(403, "only for those with the role `operator`"));
    }
    inspector.auditor.as_ref().ok_or_else(no_log)
}

fn no_log() -> Problem {
    Problem::new(404, "this server has no audit log to look at")
}

fn of_log(error: Box<dyn Error + Send + Sync>) -> Problem {
    tracing::error!(error, "the audit log cannot be read");
    Problem::new(503, "the audit log cannot be read; the log says why")
}

async fn list_audit<S: Store>(
    asks: Sees<S>,
    State(inspector): State<Inspector<S>>,
    Query(sought): Query<AuditSought>,
    page: PageQuery,
) -> Answer<Json<Page<AuditEntry>>> {
    let log = log(&asks, &inspector)?;
    let own = asks.caller.tenant;
    let is_other = |tenant: &String| own.as_ref().is_some_and(|own| own != tenant);
    if sought.tenant.as_ref().is_some_and(is_other) {
        return Ok(whole(Vec::<Written>::new()));
    }
    let before = page.after.map(|after| after.parse()).transpose();
    let look = Look {
        target: sought.target,
        subject: sought.subject,
        tenant: own.or(sought.tenant),
        what: sought.what,
        request: sought.request,
        before: before.map_err(|_| Problem::new(400, "`after` is no `next` of a page"))?,
        limit: page.limit,
    };
    let found = log.find(&look).await.map_err(of_log)?.ok_or_else(no_log)?;
    let is_full = found.len() == page.limit as usize;
    let last = found.last().filter(|_| is_full);
    Ok(Json(Page {
        next: last.map(|last| last.id.to_string()),
        items: found.into_iter().map(AuditEntry::from).collect(),
    }))
}

async fn check_audit<S: Store>(
    asks: Sees<S>,
    State(inspector): State<Inspector<S>>,
) -> Answer<Json<AuditCheck>> {
    let log = log(&asks, &inspector)?;
    if asks.caller.tenant.is_some() {
        return Err(Problem::new(403, "only for an operator of all tenants"));
    }
    let proof = log.check().await.map_err(of_log)?.ok_or_else(no_log)?;
    Ok(Json(proof.into()))
}

async fn check<S: Store>(
    asks: Sees<S>,
    State(inspector): State<Inspector<S>>,
) -> Answer<Json<Check>> {
    if asks.caller.tenant.is_some() || !asks.is_operator() {
        return Err(Problem::new(403, "only for an operator of all tenants"));
    }
    if inspector.checks.is_empty() {
        return Err(Problem::new(404, "this server knows no runner"));
    }
    let mut all = Check::default();
    for check in &inspector.checks {
        let found = check().await.map_err(of_store)?;
        all.fit += found.fit;
        all.unfit.extend(found.unfit.into_iter().map(Into::into));
    }
    Ok(Json(all))
}
