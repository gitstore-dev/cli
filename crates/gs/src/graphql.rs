use crate::{
    cli::GraphqlArgs,
    credentials::Secret,
    error::{Error, Result},
    input,
};
use cynic_parser::common::OperationType;
use serde_json::{Map, Value, json};
use std::{
    io::Read,
    time::{Duration, Instant, SystemTime},
};
pub struct Request {
    pub envelope: Value,
    pub read_only: bool,
}
pub struct Reply {
    pub body: Value,
    pub error: Option<Error>,
}
pub fn prepare(a: &GraphqlArgs) -> Result<Request> {
    let envelope = if let Some(path) = &a.input {
        input::json(&input::read(path)?)?
    } else {
        let mut fields = Map::new();
        let mut total = 0;
        for (typed, s) in a
            .fields
            .iter()
            .map(|s| (false, s))
            .chain(a.typed.iter().map(|s| (true, s)))
        {
            total += s.len();
            if total > input::LIMIT {
                return Err(Error::usage("GraphQL input exceeds 16 MiB"));
            }
            let (key, val) = s
                .split_once('=')
                .ok_or_else(|| Error::usage("GraphQL fields require key=value"))?;
            if key.is_empty()
                || !key.chars().enumerate().all(|(i, c)| {
                    c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                })
                || fields.contains_key(key)
            {
                return Err(Error::usage("GraphQL keys must be nonempty and unique"));
            }
            let value = if typed {
                if let Some(p) = val.strip_prefix('@') {
                    let text = input::read(p)?;
                    total += text.len();
                    Value::String(text)
                } else {
                    match val {
                        "true" => json!(true),
                        "false" => json!(false),
                        "null" => Value::Null,
                        _ => match val.parse::<i64>() {
                            Ok(n) if n.unsigned_abs() <= 9_007_199_254_740_991 => json!(n),
                            _ => json!(val),
                        },
                    }
                }
            } else {
                json!(val)
            };
            fields.insert(key.into(), value);
        }
        if total > input::LIMIT {
            return Err(Error::usage("GraphQL input exceeds 16 MiB"));
        }
        let query = fields
            .remove("query")
            .ok_or_else(|| Error::usage("GraphQL query is required"))?;
        let name = fields.remove("operationName");
        let mut e = json!({"query":query,"variables":fields});
        if let Some(n) = name {
            e["operationName"] = n
        }
        e
    };
    validate(envelope)
}
pub fn validate(envelope: Value) -> Result<Request> {
    let obj = envelope
        .as_object()
        .ok_or_else(|| Error::usage("GraphQL envelope must be an object"))?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "query" | "variables" | "operationName"))
    {
        return Err(Error::usage("Unsupported GraphQL envelope field"));
    }
    let query = obj
        .get("query")
        .and_then(Value::as_str)
        .filter(|q| !q.trim().is_empty())
        .ok_or_else(|| Error::usage("Query must be nonempty text"))?;
    if obj.get("variables").is_some_and(|v| !v.is_object()) {
        return Err(Error::usage("GraphQL variables must be an object"));
    }
    let name = match obj.get("operationName") {
        Some(Value::String(s)) if !s.is_empty() => Some(s.as_str()),
        None => None,
        _ => return Err(Error::usage("operationName must be nonempty text")),
    };
    let doc = cynic_parser::parse_executable_document(query)
        .map_err(|_| Error::usage("Invalid GraphQL document"))?;
    let ops: Vec<_> = doc.operations().collect();
    if ops.is_empty() || (ops.len() > 1 && name.is_none()) {
        return Err(Error::usage(
            "Select operationName for a multi-operation document",
        ));
    }
    let mut names = std::collections::HashSet::new();
    for o in &ops {
        if let Some(n) = o.name() {
            if !names.insert(n) {
                return Err(Error::usage("Operation names must be unique"));
            }
        } else if ops.len() > 1 {
            return Err(Error::usage(
                "Anonymous operation must be the only operation",
            ));
        }
    }
    let selected = if let Some(n) = name {
        ops.iter()
            .find(|o| o.name() == Some(n))
            .ok_or_else(|| Error::usage("operationName not found"))?
    } else {
        &ops[0]
    };
    if selected.operation_type() == OperationType::Subscription {
        return Err(Error::unsupported("DEP-017"));
    }
    let read_only = selected.operation_type() == OperationType::Query;
    Ok(Request {
        envelope,
        read_only,
    })
}
pub struct Client {
    http: reqwest::blocking::Client,
    endpoint: String,
    token: Option<Secret>,
    deadline: Instant,
    read_retries: u8,
    seed_backoff: bool,
}
impl Client {
    pub fn new(endpoint: &str, token: Secret, timeout: Duration) -> Result<Self> {
        Self::configured(endpoint, Some(token), timeout)
    }
    pub fn anonymous(endpoint: &str, timeout: Duration) -> Result<Self> {
        Self::configured(endpoint, None, timeout)
    }
    /// Long-running seed reads share one deadline and never retry mutations.
    pub(crate) fn for_seed(endpoint: &str, token: Secret, timeout: Duration) -> Result<Self> {
        let mut client = Self::new(endpoint, token, timeout)?;
        client.read_retries = 7;
        client.seed_backoff = true;
        Ok(client)
    }
    fn read_delay(&self, attempt: u8) -> Duration {
        if self.seed_backoff {
            Duration::from_millis(250 * (1u64 << attempt.min(4)))
        } else {
            Duration::from_millis(100)
        }
    }
    fn configured(endpoint: &str, token: Option<Secret>, timeout: Duration) -> Result<Self> {
        crate::initialize_http_tls();
        let http = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(timeout.min(Duration::from_secs(5)))
            .build()
            .map_err(|_| Error::remote("Cannot initialize HTTP client"))?;
        Ok(Self {
            http,
            endpoint: endpoint.into(),
            token,
            deadline: Instant::now() + timeout,
            read_retries: 2,
            seed_backoff: false,
        })
    }
    pub fn execute(&self, request: &Request) -> Result<Reply> {
        self.execute_inner(request).map_err(|mut error| {
            error.stage = "transport";
            if !request.read_only && !matches!(error.exit, 2..=6) {
                error.uncertain()
            } else {
                error
            }
        })
    }
    fn execute_inner(&self, request: &Request) -> Result<Reply> {
        for attempt in 0..=self.read_retries {
            let remaining = self
                .deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(Error::deadline)?;
            let mut builder = self.http.post(&self.endpoint);
            if let Some(token) = &self.token {
                builder = builder.bearer_auth(token.expose());
            }
            let sent = builder.timeout(remaining).json(&request.envelope).send();
            let mut response = match sent {
                Ok(r) => r,
                Err(e) => {
                    if e.is_timeout() {
                        return Err(if request.read_only {
                            Error::deadline()
                        } else {
                            Error::deadline().uncertain()
                        });
                    }
                    if request.read_only && attempt < self.read_retries {
                        self.pause(self.read_delay(attempt))?;
                        continue;
                    }
                    return Err(if request.read_only {
                        Error::remote("HTTP connection failed")
                    } else {
                        Error::remote("Mutation response unavailable; inspect before retrying")
                            .uncertain()
                    });
                }
            };
            let status = response.status().as_u16();
            if request.read_only
                && attempt < self.read_retries
                && (status == 429 || matches!(status, 502..=504))
            {
                let delay = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| {
                        s.parse::<u64>().map(Duration::from_secs).ok().or_else(|| {
                            httpdate::parse_http_date(s)
                                .ok()
                                .map(|d| d.duration_since(SystemTime::now()).unwrap_or_default())
                        })
                    })
                    .unwrap_or_else(|| self.read_delay(attempt));
                self.pause(delay)?;
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(match status {
                    401 | 403 => Error::auth("Server denied authentication or authorization"),
                    404 => Error::new(4, "NOT_FOUND", "Public target not found"),
                    409 => Error::new(5, "CONFLICT", "Server reported a conflict"),
                    _ => Error::remote(&format!("HTTP request failed (status {status})")),
                });
            }
            let mut bytes = Vec::new();
            response
                .by_ref()
                .take((input::LIMIT + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(|_| {
                    if request.read_only {
                        Error::remote("Cannot read response")
                    } else {
                        Error::remote("Mutation response interrupted").uncertain()
                    }
                })?;
            if bytes.len() > input::LIMIT {
                return Err(Error::remote("Response exceeds 16 MiB"));
            }
            let body = input::json(
                std::str::from_utf8(&bytes).map_err(|_| Error::remote("Response is not UTF-8"))?,
            )
            .map_err(|_| Error::remote("Response is malformed JSON"))?;
            let has_errors = body
                .get("errors")
                .and_then(Value::as_array)
                .is_some_and(|errors| !errors.is_empty());
            if !body.is_object()
                || body
                    .get("data")
                    .is_some_and(|v| !v.is_object() && !v.is_null())
                || (!body
                    .get("data")
                    .is_some_and(|v| v.is_object() || v.is_null())
                    && !has_errors)
            {
                return Err(Error::remote("Invalid GraphQL response envelope"));
            }
            if body.get("errors").is_some_and(|v| !v.is_array()) {
                return Err(Error::remote("GraphQL errors must be an array"));
            }
            let error = if body
                .get("errors")
                .and_then(Value::as_array)
                .is_some_and(|e| !e.is_empty())
            {
                let e = response_error(&body);
                Some(if request.read_only { e } else { e.uncertain() })
            } else {
                None
            };
            return Ok(Reply { body, error });
        }
        unreachable!()
    }
    fn pause(&self, delay: Duration) -> Result<()> {
        let left = self
            .deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(Error::deadline)?;
        if delay >= left {
            return Err(Error::deadline());
        }
        std::thread::sleep(delay);
        Ok(())
    }
}
fn response_error(body: &Value) -> Error {
    let codes: Vec<_> = body["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["extensions"]["code"].as_str())
        .collect();
    let mut error = if codes.contains(&"RBAC_COMMIT_OUTCOME_UNKNOWN") {
        Error::remote("RBAC commit outcome is unknown; inspect the target before retrying")
            .uncertain()
    } else if codes.contains(&"RBAC_PROJECTION_PENDING") {
        Error::remote(
            "RBAC commit may have succeeded but projection is pending; inspect before retrying",
        )
        .uncertain()
    } else if codes
        .iter()
        .any(|c| matches!(*c, "RBAC_GIT_CONFLICT" | "CONFLICT" | "ALREADY_EXISTS"))
    {
        Error::new(5, "CONFLICT", "GraphQL conflict")
    } else if codes
        .iter()
        .any(|c| matches!(*c, "FORBIDDEN" | "UNAUTHORIZED" | "UNAUTHENTICATED"))
    {
        Error::auth("GraphQL authentication or authorization failed")
    } else if codes.contains(&"NOT_FOUND") {
        Error::new(4, "NOT_FOUND", "GraphQL target not found")
    } else if codes
        .iter()
        .any(|c| matches!(*c, "CONFLICT" | "ALREADY_EXISTS"))
    {
        Error::new(5, "CONFLICT", "GraphQL conflict")
    } else if codes
        .iter()
        .any(|c| matches!(*c, "GRAPHQL_VALIDATION_FAILED" | "GRAPHQL_PARSE_FAILED"))
    {
        Error::unsupported("selected GraphQL contract incompatible with server")
    } else {
        Error::remote("GraphQL returned operation errors; inspect response data")
    };
    error.stage = "graphql";
    error
}

pub(crate) fn definite_mutation_rejection(body: &Value) -> bool {
    let Some(errors) = body["errors"]
        .as_array()
        .filter(|errors| !errors.is_empty())
    else {
        return false;
    };
    if body["data"]
        .as_object()
        .is_some_and(|data| data.values().any(Value::is_object))
    {
        return false;
    }
    errors.iter().all(|error| {
        let root_scoped = error["path"].as_array().is_none_or(|path| path.len() <= 1);
        root_scoped
            && matches!(
                error["extensions"]["code"].as_str(),
                Some(
                    "FORBIDDEN"
                        | "UNAUTHORIZED"
                        | "UNAUTHENTICATED"
                        | "NOT_FOUND"
                        | "CONFLICT"
                        | "ALREADY_EXISTS"
                        | "RBAC_GIT_CONFLICT"
                        | "GRAPHQL_VALIDATION_FAILED"
                        | "GRAPHQL_PARSE_FAILED"
                )
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_rbac_conflicts_as_rejections_but_keeps_unknown_commits_uncertain() {
        let conflict = json!({"errors":[{"extensions":{"code":"RBAC_GIT_CONFLICT"}}]});
        assert!(definite_mutation_rejection(&conflict));
        assert_eq!(response_error(&conflict).code, "CONFLICT");

        let unknown = json!({"errors":[{"extensions":{"code":"RBAC_COMMIT_OUTCOME_UNKNOWN"}}]});
        assert!(!definite_mutation_rejection(&unknown));
        assert_eq!(
            response_error(&unknown).submission.as_deref(),
            Some("unknown")
        );

        let pending = json!({"errors":[{"extensions":{"code":"RBAC_PROJECTION_PENDING"}}]});
        assert!(!definite_mutation_rejection(&pending));
        assert_eq!(
            response_error(&pending).submission.as_deref(),
            Some("unknown")
        );

        let mixed = json!({"errors":[
            {"extensions":{"code":"FORBIDDEN"}},
            {"extensions":{"code":"RBAC_COMMIT_OUTCOME_UNKNOWN"}}
        ]});
        assert!(!definite_mutation_rejection(&mixed));

        let partial = json!({
            "data":{"createRole":{"role":{"metadata":{"name":"reader"}}}},
            "errors":[{"extensions":{"code":"FORBIDDEN"}}]
        });
        assert!(!definite_mutation_rejection(&partial));

        let nested = json!({
            "data":{"createRole":null},
            "errors":[{"path":["createRole","role"],"extensions":{"code":"FORBIDDEN"}}]
        });
        assert!(!definite_mutation_rejection(&nested));
    }
}
