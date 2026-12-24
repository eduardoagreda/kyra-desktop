//! What kind of failure a text of the proxy's tells, for a host that says it
//! in its own words. The texts may be reworded; the kinds stay.

/// What a failure is, next to the text that tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProblemKind {
    /// There is no connector by that name.
    NoSuchConnector,
    /// The connector waits for the person to confirm it.
    Waiting,
    /// The connector breaks a rule, so it is not added or used.
    NotAllowed,
    /// What was asked does not fit: a name or definition that is not valid or
    /// not new, a secret the connector does not use, a confirmation or sign-in
    /// it takes none of.
    Invalid,
    /// The connector was removed, added again or changed meanwhile, or since
    /// it was shown.
    ConnectorChanged,
    /// It signs in with OAuth and has no credentials.
    NeedsSignIn,
    /// The sign-in did not finish, for none of the reasons told apart below.
    SignInFailed,
    /// The server answered the exchange of the sign-in code, but not with a
    /// token.
    TokenExchangeFailed,
    /// The person's browser could not be opened to sign in.
    BrowserNotOpened,
    /// The person did not finish signing in at the browser in the time
    /// allowed.
    SignInTimedOut,
    /// The server refused the credentials it was sent or the sign-in, or asks
    /// for some the connector has none of.
    CredentialsRefused,
    /// A secret it needs is not set, or cannot be sent as it is.
    SecretMissing,
    /// The secret store failed.
    SecretStore,
    /// A local server's program could not be run.
    ServerDidNotStart,
    /// The server did not answer in time.
    ServerDidNotAnswer,
    /// A remote server could not be connected to: not reached, an HTTP status,
    /// or a redirect that is not followed.
    ServerUnreachable,
    /// What answered did not speak MCP.
    NotMcp,
    /// The server answered the start of a session with an error.
    SessionRefused,
    /// The server stopped, or the connection to it broke, during a request.
    ServerStopped,
    /// The server answered the listing of its tools with an error.
    ListingFailed,
    /// The stored list did not verify and the server could not be asked again.
    ListNotVerified,
    /// A stored list cannot be read, parsed or masked.
    ListUnreadable,
    /// The server said its tools changed, or was started again, and they are
    /// not listed yet: its accepted tools ask.
    ToolsNotRelisted,
    /// A tool is left out of the listing.
    ToolLeftOut,
    /// A change could not be saved: the settings, the tool list, what was
    /// accepted or a pairing.
    NotSaved,
    /// Something of a connector that was removed or changed could not be
    /// cleared.
    LeftBehind,
}

/// One of [`Proxy::problems`](crate::proxy::Proxy::problems), with its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    /// The connector's name, or a program's for a pairing not saved.
    pub connector: String,
    pub reason: String,
    pub kind: ProblemKind,
    /// The listing that failed is the one a sign-in makes once it succeeded.
    pub after_sign_in: bool,
}

impl Problem {
    pub(crate) fn new(connector: &str, reason: impl Into<String>, kind: ProblemKind) -> Self {
        Self {
            connector: connector.to_string(),
            reason: reason.into(),
            kind,
            after_sign_in: false,
        }
    }
}

/// An error, or the text of one, with its kind.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Kinded<E> {
    pub error: E,
    pub kind: ProblemKind,
}

impl<E> Kinded<E> {
    pub(crate) fn new(error: E, kind: ProblemKind) -> Self {
        Self { error, kind }
    }
}

impl<E: std::fmt::Display> std::fmt::Display for Kinded<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error.fmt(f)
    }
}

impl<E: std::fmt::Debug + std::fmt::Display> std::error::Error for Kinded<E> {}
