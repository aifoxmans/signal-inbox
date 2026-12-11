use axum::{http::StatusCode, Json};
use serde_json::{json, Value};

pub type ApiResult<T> = Result<T, (StatusCode, Json<Value>)>;

pub fn err(status: StatusCode, code: &str, message: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({"error": {"code": code, "message": message}})))
}
/// Error carrying a machine-readable retry delay (FLOOD_WAIT): the
/// frontend counts down from `retry_after_secs` and disables the
/// action until it elapses instead of letting the user hammer it.
pub fn err_retry(status: StatusCode, code: &str, message: &str,
                 retry_after_secs: i64) -> (StatusCode, Json<Value>) {
    (status, Json(json!({"error": {"code": code, "message": message,
        "retry_after_secs": retry_after_secs.max(0)}})))
}
pub fn bad_request(code: &str, msg: &str) -> (StatusCode, Json<Value>) {
    err(StatusCode::BAD_REQUEST, code, msg)
}
pub fn not_found(what: &str) -> (StatusCode, Json<Value>) {
    err(StatusCode::NOT_FOUND, "NOT_FOUND", &format!("{} not found", what))
}
pub fn forbidden(code: &str, msg: &str) -> (StatusCode, Json<Value>) {
    err(StatusCode::FORBIDDEN, code, msg)
}
pub fn conflict(code: &str, msg: &str) -> (StatusCode, Json<Value>) {
    err(StatusCode::CONFLICT, code, msg)
}
pub fn unauthorized(msg: &str) -> (StatusCode, Json<Value>) {
    err(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", msg)
}
