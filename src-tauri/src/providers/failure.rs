//! Why a request to a service failed: the kind for the app, the words for the person, a short code for the journal.

/// Why a request to a service failed. The rest of the app looks at the kind, never at the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The person or the app stopped the request.
    Cancelled,
    /// No network, no time, a broken server or an unknown reason. The login stays.
    Unavailable,
    /// The service itself turned the login down.
    SignedOut,
    /// This request was refused: a limit, paid use, a model that is gone, a program that broke our rules.
    Refused,
    /// The service cannot work with this account or program.
    Unsuitable,
    /// There is no program at the given path.
    Missing,
    /// Another account answered, so the request stopped before it was sent.
    AccountChanged,
}

/// How OpenAI names a request longer than its model takes. The same refusal of Claude Code goes under it too.
pub(super) const TOO_LONG: &str = "context_length_exceeded";

/// There is no way to make it from bare text: every place says which kind it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub text: String,
    pub code: Option<String>,
    /// The check of the login before a request found it: the service itself has refused nothing.
    pub by_check: bool,
    /// The words of the service itself. The person sees them, the journal does not: they may name an account.
    pub said: Option<String>,
    /// The model does not take the pictures of the request: without them it may go.
    pub pictures: bool,
    /// The service did not understand the request itself: a simpler one may go.
    pub simpler: bool,
}

impl Failure {
    pub(super) fn new(kind: FailureKind, text: impl Into<String>) -> Self {
        Self { kind, text: text.into(), code: None, by_check: false, said: None, pictures: false, simpler: false }
    }
    pub fn cancelled() -> Self {
        Self::new(FailureKind::Cancelled, "Запрос отменён")
    }
    pub fn unavailable(text: impl Into<String>) -> Self {
        Self::new(FailureKind::Unavailable, text)
    }
    pub fn signed_out(text: impl Into<String>) -> Self {
        Self::new(FailureKind::SignedOut, text)
    }
    pub fn refused(text: impl Into<String>) -> Self {
        Self::new(FailureKind::Refused, text)
    }
    pub fn unsuitable(text: impl Into<String>) -> Self {
        Self::new(FailureKind::Unsuitable, text)
    }
    pub fn missing(text: impl Into<String>) -> Self {
        Self::new(FailureKind::Missing, text)
    }
    /// The request was longer than the model takes: a shorter one may go.
    pub fn too_long() -> Self {
        Self::refused("Разговор не помещается в эту модель. Выбери модель с большим окном или начни новую комнату").with_code(TOO_LONG)
    }
    pub fn is_too_long(&self) -> bool {
        self.code.as_deref() == Some(TOO_LONG)
    }
    pub fn account_changed() -> Self {
        Self::new(FailureKind::AccountChanged, "Аккаунт Claude изменился. Проверяю его, попробуй ещё раз")
    }
    /// Found by the check of the login before a request, so a later check lifts it.
    pub fn seen_by_check(self) -> Self {
        Self { by_check: true, ..self }
    }
    /// The code goes into the journal: only small letters, digits and `_`, at most 64. Anything else is dropped.
    pub fn with_code(self, code: impl AsRef<str>) -> Self {
        let code = code.as_ref();
        let safe = (1..=64).contains(&code.len()) && code.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
        Self { code: safe.then(|| code.to_owned()), ..self }
    }
    /// All that the person is told: our words and, after them, those of the service.
    pub fn told(&self) -> String {
        match &self.said {
            Some(said) => format!("{}. Ответ сервиса: {said}", self.text),
            None => self.text.clone(),
        }
    }
}

/// Our words alone.
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        failure.told()
    }
}

/// Why the program of a service did not start: there is none at its path, or the system refused to run it.
pub(super) fn spawn_failure(error: &std::io::Error, program: &str) -> Failure {
    if error.kind() == std::io::ErrorKind::NotFound {
        Failure::missing(format!("{program} не найден. Проверь путь к программе в настройках"))
    } else {
        Failure::unavailable(format!("Не удалось запустить {program}. Проверь путь к программе в настройках"))
    }
}

/// Names the failure of a step that says nothing about the login: `Unavailable` with these words.
pub(super) trait OrUnavailable<T> {
    fn or_unavailable(self, text: &str) -> Result<T, Failure>;
}

impl<T> OrUnavailable<T> for Option<T> {
    fn or_unavailable(self, text: &str) -> Result<T, Failure> {
        self.ok_or_else(|| Failure::unavailable(text))
    }
}

impl<T, E> OrUnavailable<T> for Result<T, E> {
    fn or_unavailable(self, text: &str) -> Result<T, Failure> {
        self.map_err(|_| Failure::unavailable(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_kept_only_when_it_is_safe_for_the_journal() {
        let code = |code: &str| Failure::refused("Отказ").with_code(code).code;
        assert_eq!(code("refresh_token_reused").as_deref(), Some("refresh_token_reused"));
        assert_eq!(code("403").as_deref(), Some("403"));
        for bad in ["", "person@example.invalid", "Bearer abc", "eyJhbGciOi.J9", &"a".repeat(65)] {
            assert_eq!(code(bad), None, "{bad}");
        }
    }
    #[test]
    fn a_missing_program_differs_from_one_that_did_not_start() {
        let failure = |kind| spawn_failure(&std::io::Error::from(kind), "Claude Code");
        let missing = failure(std::io::ErrorKind::NotFound);
        assert_eq!(
            (missing.kind, missing.text.as_str()),
            (FailureKind::Missing, "Claude Code не найден. Проверь путь к программе в настройках")
        );
        assert_eq!(failure(std::io::ErrorKind::PermissionDenied).kind, FailureKind::Unavailable);
    }
}
