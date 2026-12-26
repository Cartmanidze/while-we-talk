//! GigaChat does not take the key itself: at another address it gives a pass for it, good for half an hour.

use super::net::{lost, secret};
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// The kinds of access: for a person, for a company that pays ahead and for one that pays later. A key is good for one of them,
/// and only the attempt tells for which.
const SCOPES: [&str; 3] = ["GIGACHAT_API_PERS", "GIGACHAT_API_B2B", "GIGACHAT_API_CORP"];
/// How GigaChat numbers its refusals.
const BAD_KEY: [u64; 2] = [4, 6];
const OTHER_SCOPE: u64 = 7;
const USUAL_LIFE: Duration = Duration::from_secs(25 * 60);
/// A pass that ends sooner is not taken along: a question may be long.
const TOO_LATE: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub(super) struct Pass {
    pub token: String,
    pub scope: String,
    until: SystemTime,
}
impl Pass {
    pub fn is_good(&self) -> bool {
        self.until > SystemTime::now() + TOO_LATE
    }
}

/// `known`: the kind of access that was right the last time.
pub(super) async fn enter(net: &Net, key: &str, known: Option<&str>) -> Result<Pass, Failure> {
    let door = Url::parse(&net.door).or_unavailable("Ошибка адреса входа")?;
    let near = address::near(&door);
    let others = SCOPES.into_iter().filter(|scope| Some(*scope) != known);
    for scope in known.into_iter().chain(others) {
        let request = net.client(&door).post(door.clone()).form(&[("scope", scope)]);
        let request = request.header("Authorization", secret(&format!("Basic {key}"))?).header("RqUID", random_uuid()).header("Accept", "application/json");
        let sent = async { request.send().await.map_err(|error| lost(&error, near)) };
        let (status, body) = net.read(near, sent).await?;
        let told: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            let token = told["access_token"].as_str().or_unavailable(stream::NO_API)?.to_owned();
            return Ok(Pass { token, scope: scope.into(), until: end_of(&told["expires_at"]) });
        }
        match told["code"].as_u64() {
            Some(OTHER_SCOPE) => continue,
            Some(code) if BAD_KEY.contains(&code) => break,
            _ => return Err(refusal::read(status, &body, key, None)),
        }
    }
    Err(Failure::signed_out(refusal::KEY_REFUSED).with_code("gigachat_key"))
}
/// The documents have the time in seconds, the server gives it in milliseconds.
fn end_of(told: &Value) -> SystemTime {
    let end = told.as_u64().map(|end| UNIX_EPOCH + if end > 1_000_000_000_000 { Duration::from_millis(end) } else { Duration::from_secs(end) });
    end.unwrap_or_else(|| SystemTime::now() + USUAL_LIFE)
}
