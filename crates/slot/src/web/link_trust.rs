//! `/api/link/trust`: the cross-version link policy and the per-pair list.
//!
//! The handheld asks the questions and writes its verdicts to
//! `linkSlot/Config/link_trust.toml`; this page is where the player changes the
//! policy and repairs the list afterwards.  Both sides go through
//! [`crate::link_trust::mutate`], which re-reads before writing, so a verdict
//! written mid-session and a policy change from the browser never undo each
//! other.
//!
//! - `GET  /api/link/trust`         → `{ policy, pairs: [...] }`
//! - `PUT  /api/link/trust`         → `{ policy: "off" | "ask" | "auto" }`
//! - `POST /api/link/trust/entry`   → `{ a, b, state: "allowed" | "blocked" | "delete" }`

use serde_json::{json, Value};

use crate::link_trust::{self, LinkTrust, PairId, Policy, Verdict};
use crate::web::http::{Request, Response};
use crate::web::Shared;

/// `GET /api/link/trust`: the current policy and every remembered pair.
pub(crate) fn list(shared: &Shared, _request: &Request) -> Response {
    let trust = LinkTrust::load(&shared.root);
    Response::json(200, snapshot(&trust))
}

/// `PUT /api/link/trust`: change the policy.  The device reloads the file
/// before its next link start, so no restart is needed.
pub(crate) fn save_policy(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = body(request)?;
        let policy = value
            .get("policy")
            .and_then(Value::as_str)
            .and_then(Policy::parse)
            .ok_or_else(|| Response::error(400, "policy must be off, ask or auto"))?;
        let trust = link_trust::mutate(&shared.root, |trust| trust.set_policy(policy));
        Ok(Response::json(200, snapshot(&trust)))
    })();
    handled.unwrap_or_else(|error| error)
}

/// `POST /api/link/trust/entry`: allow, block or forget one pair.  Only pairs
/// already in the list can be edited; the page never invents a pair.
pub(crate) fn save_entry(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = body(request)?;
        let a = value.get("a").and_then(Value::as_str).unwrap_or_default();
        let b = value.get("b").and_then(Value::as_str).unwrap_or_default();
        let pair = pair_from_hex(a, b)
            .ok_or_else(|| Response::error(400, "a and b must be sha256 hex"))?;
        let state = value
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let verdict = match state {
            "allowed" => Some(Verdict::Allowed),
            "blocked" => Some(Verdict::Blocked),
            "delete" => None,
            _ => {
                return Err(Response::error(
                    400,
                    "state must be allowed, blocked or delete",
                ))
            }
        };
        let trust = link_trust::mutate(&shared.root, |trust| match verdict {
            Some(verdict) => trust.set_verdict(&pair, verdict),
            None => {
                trust.remove(&pair);
            }
        });
        if verdict.is_some() && trust.entry(&pair).is_none() {
            return Err(Response::error(404, "pair is not in the list"));
        }
        if let (Some(verdict), Some(saved)) = (verdict, trust.verdict(&pair)) {
            if saved != verdict {
                return Err(Response::error(500, "could not save the pair"));
            }
        }
        Ok(Response::json(200, snapshot(&trust)))
    })();
    handled.unwrap_or_else(|error| error)
}

fn body(request: &Request) -> Result<Value, Response> {
    super::http::json_body(request).map_err(|error| Response::error(error.status, error.message))
}

/// Canonicalise a pair from the page.  Hex digests compare like the bytes they
/// encode, so sorting the lowercase strings is the same canonical order the
/// device uses.
fn pair_from_hex(a: &str, b: &str) -> Option<PairId> {
    let a = a.trim().to_ascii_lowercase();
    let b = b.trim().to_ascii_lowercase();
    let hex = |text: &str| text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    if !hex(&a) || !hex(&b) {
        return None;
    }
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    Some(PairId { a, b })
}

fn snapshot(trust: &LinkTrust) -> Value {
    json!({
        "policy": trust.policy().as_str(),
        "pairs": trust
            .entries()
            .iter()
            .map(|entry| {
                json!({
                    "a": entry.pair.a,
                    "b": entry.pair.b,
                    "state": entry.verdict.as_str(),
                    "attempts": entry.attempts,
                    "last_at": entry.last_at,
                    "last_bytes": entry.last_bytes,
                    "last_secs": entry.last_secs,
                    "outcome": entry.outcome.map(|outcome| outcome.as_str()),
                    "note": entry.note,
                })
            })
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_arrives_canonical_whichever_order_the_page_posts() {
        let a = "aa".repeat(32);
        let b = "bb".repeat(32);
        let first = pair_from_hex(&a, &b).expect("valid pair");
        let second = pair_from_hex(&b, &a).expect("valid pair");
        assert_eq!(first, second);
        assert_eq!(first.a, a);
        assert_eq!(first.b, b);
    }

    #[test]
    fn junk_digests_are_refused_instead_of_stored() {
        assert!(pair_from_hex("", "bb").is_none());
        assert!(pair_from_hex(&"zz".repeat(32), &"bb".repeat(32)).is_none());
        assert!(pair_from_hex(&"aa".repeat(31), &"bb".repeat(32)).is_none());
    }

    #[test]
    fn a_trust_snapshot_carries_the_policy_and_the_records() {
        let mut trust = LinkTrust::default();
        trust.set_policy(Policy::Auto);
        let pair = PairId::new(&[1u8; 32], &[2u8; 32]);
        trust.note_attempt(&pair, "cable", "gpsp", "RUBY ↔ SAPP");
        let value = snapshot(&trust);
        assert_eq!(value["policy"], "auto");
        assert_eq!(value["pairs"][0]["state"], "pending");
        assert_eq!(value["pairs"][0]["note"], "RUBY ↔ SAPP");
    }
}
