- **A refused account is no longer worded only as a lost sign-in.**
  ACP's `auth_required` (`-32000`) also comes back when the account's plan
  does not include the app, or when the service no longer serves that client.
  Signing in again heals neither. Such a failure used to read « the app's
  sign-in has expired or was revoked ». It now reads « the app refused this
  account: its sign-in has expired or was revoked, or its plan or client is
  not served ». The failure is still final and never retried, the engine
  still never repeats the adapter's own words, and the `cause` field stays
  `sign_in_expired`.
