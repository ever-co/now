// SPDX-License-Identifier: Apache-2.0
//! An in-process fake Gauzy — the only Gauzy a test may write to (spec 041 FR-013).
//!
//! # What it copies from Gauzy, and why each part is here
//!
//! - **The time-log routes behind their permissions**: create needs `ALLOW_MANUAL_TIME`, update
//!   `ALLOW_MODIFY_TIME`, delete `ALLOW_DELETE_TIME`, all behind a bearer token and a `Tenant-Id`
//!   header that must name the token's tenant; logging time for an employee other than the caller
//!   needs `CHANGE_SELECTED_EMPLOYEE`.
//! - **The conflict listing** (`GET /api/timesheet/time-log/conflict`): the employee's live logs
//!   over a window, whoever wrote them — what a connector reads to avoid other people's time.
//! - **The refresh rotation**: `POST /api/auth/refresh-token` answers a new access token AND a new
//!   refresh token, and the spent one stops working. Access tokens are JWT-shaped with an `exp`
//!   ([`FakeGauzy::set_access_lifetime`]), so a connector that caches them can be checked.
//! - **The soft delete**: a deleted log keeps its row (`deleted`), as Gauzy's default delete does.
//! - **The overlap rule** (`TimeLogService.addManualTime`, and the update's conflict check): a
//!   write whose interval overlaps another live log of the same employee DELETES the overlapped
//!   time — a log covered whole is lost, a log covered in part is cut. This is the rule that makes
//!   overlapping intervals a data-loss defect rather than a cosmetic one, and a fake without it
//!   would let that defect pass every test.
//! - **A request log**, so "a second run writes nothing" is an assertion about requests that were
//!   never made, not about rows that happen to look the same — and the bearer tokens presented, so
//!   "this Gauzy never saw another Gauzy's token" is an assertion too ([`FakeGauzy::bearers`]).
//! - **Paged employees**: `GET /api/employee` honours `take` and `skip` and answers `{items, total}`,
//!   and [`FakeGauzy::cap_employee_page`] makes it answer fewer than asked, as a Gauzy with its own
//!   page limit would.
//! - **Slow answers** ([`FakeGauzy::slow`]): the request is handled — a refresh rotates the token —
//!   and only the answer waits, which is the moment a caller that gives up loses what Gauzy did.
//!
//! Failures are injected explicitly ([`FakeGauzy::fail_writes`], [`FakeGauzy::fail_refresh`],
//! [`FakeGauzy::reject_access`], [`FakeGauzy::revoke_refresh`], [`FakeGauzy::inject`]); nothing
//! here fails at random.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// What the fake is seeded with.
#[derive(Debug, Clone)]
pub struct FakeConfig {
    /// The tenant every call must name.
    pub tenant_id: String,
    /// The organisation the employees belong to.
    pub organization_id: String,
    /// `(id, full name)` of each employee.
    pub employees: Vec<(String, String)>,
    /// The connector user's permissions.
    pub permissions: Vec<String>,
    /// The refresh token the seller would paste into the console.
    pub refresh_token: String,
}

impl FakeConfig {
    /// A tenant with the given employees, and a connector user holding every permission the
    /// connector needs: the three time permissions and `CHANGE_SELECTED_EMPLOYEE`.
    #[must_use]
    pub fn with_employees(employees: &[&str]) -> Self {
        Self {
            tenant_id: "00000000-0000-4000-8000-00000000000a".to_owned(),
            organization_id: "00000000-0000-4000-8000-00000000000b".to_owned(),
            employees: employees
                .iter()
                .map(|id| ((*id).to_owned(), format!("Employee {id}")))
                .collect(),
            permissions: vec![
                crate::ALLOW_MANUAL_TIME.to_owned(),
                crate::ALLOW_MODIFY_TIME.to_owned(),
                crate::ALLOW_DELETE_TIME.to_owned(),
                crate::CHANGE_SELECTED_EMPLOYEE.to_owned(),
            ],
            refresh_token: "fake-refresh-0".to_owned(),
        }
    }

    /// The same, without one permission — for a connection test that must refuse.
    #[must_use]
    pub fn without_permission(mut self, permission: &str) -> Self {
        self.permissions.retain(|held| held != permission);
        self
    }
}

/// One time log the fake holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four independent facts a test asserts on, not a state machine in disguise"
)]
pub struct FakeLog {
    /// Its id.
    pub id: String,
    /// Whose time.
    pub employee_id: String,
    /// The project, if one was sent.
    pub project_id: Option<String>,
    /// Start, as it stands now (an overlap may have cut it).
    pub started_at: OffsetDateTime,
    /// Stop, as it stands now.
    pub stopped_at: OffsetDateTime,
    /// The source the writer sent.
    pub source: String,
    /// The log type the writer sent.
    pub log_type: String,
    /// The description.
    pub description: String,
    /// The reason.
    pub reason: String,
    /// Whether it is billable.
    pub is_billable: bool,
    /// Soft-deleted through the delete route: the row is kept.
    pub deleted: bool,
    /// Erased by the overlap rule — the data loss a connector must never cause.
    pub lost: bool,
    /// Cut short by the overlap rule.
    pub cut: bool,
}

impl FakeLog {
    /// Minutes the log covers now.
    #[must_use]
    pub fn minutes(&self) -> i64 {
        (self.stopped_at - self.started_at).whole_minutes()
    }

    /// Whether the log is live: neither deleted nor lost.
    #[must_use]
    pub fn is_live(&self) -> bool {
        !self.deleted && !self.lost
    }
}

/// One request the fake received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    /// `GET`, `POST`, …
    pub method: String,
    /// The path and query.
    pub target: String,
}

/// An answer the fake gives the next request instead of handling it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Injected {
    /// `307` to this location.
    Redirect(String),
    /// This status, with this body sent as-is (`text/html`).
    Raw(u16, String),
    /// `200` with a body of this many bytes; `chunked` sends it without a `Content-Length`.
    Oversized {
        /// The body's size.
        bytes: usize,
        /// Whether to omit the length.
        chunked: bool,
    },
}

#[derive(Debug)]
struct Inner {
    config: FakeConfig,
    refresh_token: Option<String>,
    access_token: Option<String>,
    access_lifetime: i64,
    minted: u64,
    instance: u64,
    logs: Vec<FakeLog>,
    requests: Vec<Recorded>,
    failures: Vec<(u16, String)>,
    refresh_failures: VecDeque<u16>,
    rejected_access: usize,
    injected: VecDeque<Injected>,
    injected_on: Vec<(String, Injected)>,
    bearers: Vec<String>,
    delays: Vec<(String, Duration)>,
    employee_page_cap: Option<usize>,
}

type Shared = Arc<Mutex<Inner>>;

fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Inner> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A running fake, bound to `127.0.0.1` on a free port. Dropping it stops the server.
#[derive(Debug)]
pub struct FakeGauzy {
    url: String,
    port: u16,
    shared: Shared,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeGauzy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeGauzy {
    /// Starts the fake.
    ///
    /// # Errors
    /// The bind error, when no loopback port is free.
    pub async fn start(config: FakeConfig) -> std::io::Result<Self> {
        let shared: Shared = Arc::new(Mutex::new(Inner {
            refresh_token: Some(config.refresh_token.clone()),
            config,
            access_token: None,
            access_lifetime: 3_600,
            minted: 0,
            instance: INSTANCES.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            logs: Vec::new(),
            requests: Vec::new(),
            failures: Vec::new(),
            refresh_failures: VecDeque::new(),
            rejected_access: 0,
            injected: VecDeque::new(),
            injected_on: Vec::new(),
            bearers: Vec::new(),
            delays: Vec::new(),
            employee_page_cap: None,
        }));
        let router = Router::new()
            .route("/api/auth/refresh-token", post(refresh))
            .route("/api/role-permissions/me", get(permissions))
            .route("/api/employee", get(employees))
            .route("/api/timesheet/time-log", post(create).delete(delete))
            .route("/api/timesheet/time-log/conflict", get(conflict))
            .route("/api/timesheet/time-log/{id}", put(update))
            .layer(axum::middleware::from_fn_with_state(
                Arc::clone(&shared),
                record,
            ))
            .with_state(Arc::clone(&shared));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let url = format!("http://127.0.0.1:{port}");
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self {
            url,
            port,
            shared,
            task,
        })
    }

    /// `http://127.0.0.1:{port}` — what a connection's `api_url` is set to.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The port the fake listens on, for a URL that names it another way (`localhost`).
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The tenant the fake answers for.
    #[must_use]
    pub fn tenant_id(&self) -> String {
        lock(&self.shared).config.tenant_id.clone()
    }

    /// The organisation the fake answers for.
    #[must_use]
    pub fn organization_id(&self) -> String {
        lock(&self.shared).config.organization_id.clone()
    }

    /// The refresh token currently valid — the one a correct connector holds after a rotation.
    #[must_use]
    pub fn refresh_token(&self) -> Option<String> {
        lock(&self.shared).refresh_token.clone()
    }

    /// Every request received, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<Recorded> {
        lock(&self.shared).requests.clone()
    }

    /// How many refresh exchanges were made.
    #[must_use]
    pub fn refreshes(&self) -> usize {
        self.requests()
            .iter()
            .filter(|request| request.target == "/api/auth/refresh-token")
            .count()
    }

    /// Forgets the request log, so the next assertion is about what happens from here.
    pub fn clear_requests(&self) {
        lock(&self.shared).requests.clear();
    }

    /// Every log, deleted and lost ones included.
    #[must_use]
    pub fn logs(&self) -> Vec<FakeLog> {
        lock(&self.shared).logs.clone()
    }

    /// The live logs: neither soft-deleted nor erased by an overlap.
    #[must_use]
    pub fn live_logs(&self) -> Vec<FakeLog> {
        self.logs().into_iter().filter(FakeLog::is_live).collect()
    }

    /// A log somebody else put there — a desktop timer's, a person's — for an employee. Returns its
    /// id.
    #[must_use = "the id is how a test finds the log again"]
    pub fn seed_log(
        &self,
        employee_id: &str,
        started_at: OffsetDateTime,
        stopped_at: OffsetDateTime,
        source: &str,
    ) -> String {
        let mut inner = lock(&self.shared);
        inner.minted += 1;
        let id = format!("00000000-0000-4000-a000-{:012}", inner.minted);
        inner.logs.push(FakeLog {
            id: id.clone(),
            employee_id: employee_id.to_owned(),
            project_id: None,
            started_at,
            stopped_at,
            source: source.to_owned(),
            log_type: "TRACKED".to_owned(),
            description: "time somebody else logged".to_owned(),
            reason: String::new(),
            is_billable: true,
            deleted: false,
            lost: false,
            cut: false,
        });
        id
    }

    /// The next `count` time-log writes (create, update, delete) answer `status` with `message`.
    pub fn fail_writes(&self, status: u16, count: usize, message: &str) {
        let mut inner = lock(&self.shared);
        for _ in 0..count {
            inner.failures.push((status, message.to_owned()));
        }
    }

    /// The next `count` refresh exchanges answer `status`.
    pub fn fail_refresh(&self, status: u16, count: usize) {
        let mut inner = lock(&self.shared);
        for _ in 0..count {
            inner.refresh_failures.push_back(status);
        }
    }

    /// Access tokens minted from now on expire `seconds` after they are minted (their `exp`).
    pub fn set_access_lifetime(&self, seconds: i64) {
        lock(&self.shared).access_lifetime = seconds;
    }

    /// The next `count` authenticated calls answer `401`, as an access token that expired between a
    /// refresh and its use would; a refresh still works.
    pub fn reject_access(&self, count: usize) {
        lock(&self.shared).rejected_access += count;
    }

    /// The current access token stops working (it expired); a refresh mints a working one.
    pub fn expire_access(&self) {
        lock(&self.shared).access_token = None;
    }

    /// The refresh token stops working too: the connector user's session was revoked in Gauzy.
    pub fn revoke_refresh(&self) {
        let mut inner = lock(&self.shared);
        inner.refresh_token = None;
        inner.access_token = None;
    }

    /// The next request, whatever it is, gets `answer` instead of being handled.
    pub fn inject(&self, answer: Injected) {
        lock(&self.shared).injected.push_back(answer);
    }

    /// The next request to `path` gets `answer` instead of being handled; others are untouched.
    pub fn inject_on(&self, path: &str, answer: Injected) {
        lock(&self.shared)
            .injected_on
            .push((path.to_owned(), answer));
    }

    /// The access token currently valid, the one a refresh minted last.
    #[must_use]
    pub fn access_token(&self) -> Option<String> {
        lock(&self.shared).access_token.clone()
    }

    /// Every bearer token presented to this fake, in order.
    #[must_use]
    pub fn bearers(&self) -> Vec<String> {
        lock(&self.shared).bearers.clone()
    }

    /// Requests to `path` are handled at once and answered `delay` later; `Duration::ZERO` ends it.
    pub fn slow(&self, path: &str, delay: Duration) {
        let mut inner = lock(&self.shared);
        inner.delays.retain(|(slowed, _)| slowed != path);
        if !delay.is_zero() {
            inner.delays.push((path.to_owned(), delay));
        }
    }

    /// The employee listing answers at most `cap` per page, whatever `take` asks for.
    pub fn cap_employee_page(&self, cap: usize) {
        lock(&self.shared).employee_page_cap = Some(cap);
    }
}

fn injected_response(answer: Injected) -> Response {
    match answer {
        Injected::Redirect(location) => {
            let mut response = StatusCode::TEMPORARY_REDIRECT.into_response();
            if let Ok(value) = HeaderValue::from_str(&location) {
                response.headers_mut().insert(header::LOCATION, value);
            }
            response
        }
        Injected::Raw(status, body) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            [(header::CONTENT_TYPE, "text/html")],
            body,
        )
            .into_response(),
        Injected::Oversized { bytes, chunked } => {
            if chunked {
                let chunks =
                    (0..bytes.div_ceil(8_192)).map(|_| Ok::<_, std::io::Error>(vec![b' '; 8_192]));
                Response::new(Body::from_stream(tokio_stream::iter(chunks)))
            } else {
                vec![b' '; bytes].into_response()
            }
        }
    }
}

async fn record(
    State(shared): State<Shared>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let method: &Method = request.method();
    let uri: &Uri = request.uri();
    let entry = Recorded {
        method: method.as_str().to_owned(),
        target: uri
            .path_and_query()
            .map_or_else(|| uri.path().to_owned(), ToString::to_string),
    };
    let bearer = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::to_owned);
    let (injected, delay) = {
        let mut inner = lock(&shared);
        let aimed = inner
            .injected_on
            .iter()
            .position(|(path, _)| uri.path() == path);
        inner.requests.push(entry);
        if let Some(bearer) = bearer {
            inner.bearers.push(bearer);
        }
        let delay = inner
            .delays
            .iter()
            .find(|(path, _)| uri.path() == path)
            .map(|(_, delay)| *delay);
        let injected = match aimed {
            Some(at) => Some(inner.injected_on.remove(at).1),
            None => inner.injected.pop_front(),
        };
        (injected, delay)
    };
    let response = match injected {
        Some(answer) => injected_response(answer),
        None => next.run(request).await,
    };
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    response
}

fn refusal(status: StatusCode, message: &str) -> Response {
    (
        status,
        Json(json!({ "statusCode": status.as_u16(), "message": message })),
    )
        .into_response()
}

/// The bearer and tenant checks every authed route makes, then the permission.
#[expect(
    clippy::result_large_err,
    reason = "the refusal IS the response; boxing it in a test fake buys nothing"
)]
fn admit(inner: &mut Inner, headers: &HeaderMap, permission: Option<&str>) -> Result<(), Response> {
    if inner.rejected_access > 0 {
        inner.rejected_access -= 1;
        return Err(refusal(StatusCode::UNAUTHORIZED, "Unauthorized"));
    }
    let bearer = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if bearer.is_none() || bearer != inner.access_token.as_deref() {
        return Err(refusal(StatusCode::UNAUTHORIZED, "Unauthorized"));
    }
    let tenant = headers
        .get("tenant-id")
        .and_then(|value| value.to_str().ok());
    if tenant != Some(inner.config.tenant_id.as_str()) {
        return Err(refusal(StatusCode::FORBIDDEN, "Forbidden resource"));
    }
    if let Some(permission) = permission
        && !inner
            .config
            .permissions
            .iter()
            .any(|held| held == permission)
    {
        return Err(refusal(StatusCode::FORBIDDEN, "Forbidden resource"));
    }
    Ok(())
}

fn injected(inner: &mut Inner) -> Option<Response> {
    if inner.failures.is_empty() {
        return None;
    }
    let (status, message) = inner.failures.remove(0);
    Some(refusal(
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        &message,
    ))
}

/// Which fake minted a token: two fakes started in one second would otherwise mint the very same
/// access token, and "this Gauzy never saw that one's token" could not be told apart.
static INSTANCES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A JWT-shaped token whose payload carries `exp`, as Gauzy's access tokens do, and the minting
/// fake's own `iss`.
fn jwt(instance: u64, serial: u64, expires: i64) -> String {
    let encode = |value: &Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string().as_bytes())
    };
    format!(
        "{}.{}.fake-signature",
        encode(&json!({ "alg": "none", "typ": "JWT" })),
        encode(&json!({ "exp": expires, "jti": serial, "iss": format!("fake-gauzy-{instance}") }))
    )
}

async fn refresh(State(shared): State<Shared>, Json(body): Json<Value>) -> Response {
    let mut inner = lock(&shared);
    if let Some(status) = inner.refresh_failures.pop_front() {
        return refusal(
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            "injected refresh failure",
        );
    }
    let presented = body.get("refresh_token").and_then(Value::as_str);
    if presented.is_none() || presented != inner.refresh_token.as_deref() {
        return refusal(StatusCode::UNAUTHORIZED, "Unauthorized");
    }
    inner.minted += 1;
    let expires = OffsetDateTime::now_utc().unix_timestamp() + inner.access_lifetime;
    let access = jwt(inner.instance, inner.minted, expires);
    let refresh = format!("fake-refresh-{}", inner.minted);
    inner.access_token = Some(access.clone());
    inner.refresh_token = Some(refresh.clone());
    Json(json!({ "token": access, "refresh_token": refresh })).into_response()
}

async fn permissions(State(shared): State<Shared>, headers: HeaderMap) -> Response {
    let mut inner = lock(&shared);
    if let Err(refused) = admit(&mut inner, &headers, None) {
        return refused;
    }
    let rows: Vec<Value> = inner
        .config
        .permissions
        .iter()
        .map(|permission| json!({ "permission": permission, "enabled": true }))
        .collect();
    Json(Value::Array(rows)).into_response()
}

async fn employees(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let mut inner = lock(&shared);
    if let Err(refused) = admit(&mut inner, &headers, None) {
        return refused;
    }
    let number = |key: &str| query.get(key).and_then(|value| value.parse::<usize>().ok());
    let total = inner.config.employees.len();
    let skip = number("skip").unwrap_or(0);
    let take = number("take")
        .unwrap_or(total)
        .min(inner.employee_page_cap.unwrap_or(usize::MAX));
    let items: Vec<Value> = inner
        .config
        .employees
        .iter()
        .skip(skip)
        .take(take)
        .map(|(id, name)| json!({ "id": id, "fullName": name }))
        .collect();
    Json(json!({ "items": items, "total": total })).into_response()
}

fn instant(body: &Value, key: &str) -> Option<OffsetDateTime> {
    body.get(key)
        .and_then(Value::as_str)
        .and_then(|text| OffsetDateTime::parse(text, &Rfc3339).ok())
}

fn text(body: &Value, key: &str) -> String {
    body.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn stamp(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

/// The employee's live logs over the window — Gauzy's conflict query.
async fn conflict(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let mut inner = lock(&shared);
    if let Err(refused) = admit(&mut inner, &headers, None) {
        return refused;
    }
    let parse = |key: &str| {
        query
            .get(key)
            .and_then(|text| OffsetDateTime::parse(text, &Rfc3339).ok())
    };
    let (Some(employee), Some(start), Some(end)) = (
        query.get("employeeId"),
        parse("startDate"),
        parse("endDate"),
    ) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "employeeId, startDate and endDate are required",
        );
    };
    let rows: Vec<Value> = inner
        .logs
        .iter()
        .filter(|log| log.is_live() && &log.employee_id == employee)
        .filter(|log| log.started_at < end && log.stopped_at > start)
        .map(|log| {
            json!({
                "id": log.id,
                "employeeId": log.employee_id,
                "startedAt": stamp(log.started_at),
                "stoppedAt": stamp(log.stopped_at),
                "source": log.source,
            })
        })
        .collect();
    Json(Value::Array(rows)).into_response()
}

/// Gauzy's conflict resolution: the overlapped time of every other live log of the employee goes.
fn resolve_overlaps(
    logs: &mut [FakeLog],
    employee: &str,
    start: OffsetDateTime,
    stop: OffsetDateTime,
    ignore: Option<&str>,
) {
    for log in logs.iter_mut() {
        if !log.is_live() || log.employee_id != employee || Some(log.id.as_str()) == ignore {
            continue;
        }
        if log.started_at >= stop || log.stopped_at <= start {
            continue;
        }
        if log.started_at >= start && log.stopped_at <= stop {
            log.lost = true;
        } else if log.started_at < start {
            log.stopped_at = start;
            log.cut = true;
        } else {
            log.started_at = stop;
            log.cut = true;
        }
    }
}

/// The body checks `addManualTime` makes: a known employee the caller may log time for, and a real
/// interval.
#[expect(
    clippy::result_large_err,
    reason = "the refusal IS the response; boxing it in a test fake buys nothing"
)]
fn interval(
    inner: &Inner,
    body: &Value,
) -> Result<(String, OffsetDateTime, OffsetDateTime), Response> {
    let employee = text(body, "employeeId");
    if !inner.config.employees.iter().any(|(id, _)| *id == employee) {
        return Err(refusal(StatusCode::BAD_REQUEST, "Employee not found"));
    }
    // The connector user is never the employee, so this is `assertCanWriteTimeFor`'s question.
    if !inner
        .config
        .permissions
        .iter()
        .any(|held| held == crate::CHANGE_SELECTED_EMPLOYEE)
    {
        return Err(refusal(
            StatusCode::FORBIDDEN,
            "You do not have permission to log time for this employee",
        ));
    }
    match (instant(body, "startedAt"), instant(body, "stoppedAt")) {
        (Some(start), Some(stop)) if start < stop => Ok((employee, start, stop)),
        _ => Err(refusal(
            StatusCode::BAD_REQUEST,
            "Please select valid Date, start time and end time",
        )),
    }
}

async fn create(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mut inner = lock(&shared);
    if let Err(refused) = admit(&mut inner, &headers, Some(crate::ALLOW_MANUAL_TIME)) {
        return refused;
    }
    if let Some(failure) = injected(&mut inner) {
        return failure;
    }
    let (employee, start, stop) = match interval(&inner, &body) {
        Ok(parts) => parts,
        Err(refused) => return refused,
    };
    resolve_overlaps(&mut inner.logs, &employee, start, stop, None);
    inner.minted += 1;
    let id = format!("00000000-0000-4000-9000-{:012}", inner.minted);
    inner.logs.push(FakeLog {
        id: id.clone(),
        employee_id: employee,
        project_id: body
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        started_at: start,
        stopped_at: stop,
        source: text(&body, "source"),
        log_type: text(&body, "logType"),
        description: text(&body, "description"),
        reason: text(&body, "reason"),
        is_billable: body.get("isBillable").and_then(Value::as_bool) == Some(true),
        deleted: false,
        lost: false,
        cut: false,
    });
    Json(json!({ "id": id })).into_response()
}

async fn update(
    State(shared): State<Shared>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let mut inner = lock(&shared);
    if let Err(refused) = admit(&mut inner, &headers, Some(crate::ALLOW_MODIFY_TIME)) {
        return refused;
    }
    if let Some(failure) = injected(&mut inner) {
        return failure;
    }
    let (employee, start, stop) = match interval(&inner, &body) {
        Ok(parts) => parts,
        Err(refused) => return refused,
    };
    if !inner.logs.iter().any(|log| log.id == id && log.is_live()) {
        return refusal(StatusCode::NOT_FOUND, "Record not found");
    }
    resolve_overlaps(&mut inner.logs, &employee, start, stop, Some(&id));
    if let Some(log) = inner.logs.iter_mut().find(|log| log.id == id) {
        log.employee_id = employee;
        log.project_id = body
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        log.started_at = start;
        log.stopped_at = stop;
        log.description = text(&body, "description");
        log.reason = text(&body, "reason");
        if let Some(source) = body.get("source").and_then(Value::as_str) {
            source.clone_into(&mut log.source);
        }
    }
    Json(json!({ "id": id })).into_response()
}

async fn delete(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let mut inner = lock(&shared);
    if let Err(refused) = admit(&mut inner, &headers, Some(crate::ALLOW_DELETE_TIME)) {
        return refused;
    }
    if let Some(failure) = injected(&mut inner) {
        return failure;
    }
    if query.get("forceDelete").map(String::as_str) == Some("true") {
        // A hard delete is a capability this connector must never use; refusing it here makes the
        // attempt visible instead of indistinguishable from the soft delete.
        return refusal(StatusCode::BAD_REQUEST, "the fake refuses a hard delete");
    }
    let ids: Vec<String> = query
        .iter()
        .filter(|(key, _)| key.starts_with("logIds"))
        .map(|(_, value)| value.clone())
        .collect();
    if ids.is_empty() {
        return refusal(StatusCode::BAD_REQUEST, "logIds should not be empty");
    }
    let mut affected = 0;
    for log in &mut inner.logs {
        if ids.contains(&log.id) && !log.deleted {
            log.deleted = true;
            affected += 1;
        }
    }
    Json(json!({ "affected": affected })).into_response()
}
