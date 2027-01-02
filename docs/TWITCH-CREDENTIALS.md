# Twitch account storage

Twitch sign-in is optional. The desktop app uses the system browser and the
[Twitch Authorization Code flow with PKCE](https://dev.twitch.tv/docs/authentication/getting-tokens-oauth/).
Only the public client ID ships with the app. Twitch asks for `clips:edit`.
During sign-in, FastClipper briefly listens on loopback for the registered
`http://localhost:3000` redirect. It sends the authorization code and proof
of that sign-in to Twitch. It never asks for a password or a pasted token.

FastClipper stores the account as a Windows Data Protection API (DPAPI)
record bound to the current Windows user and profile directory. The access
and refresh tokens, account ID, login and client ID are inside that record.
This protects data at rest. Programs already running as the same Windows
user may still have access. If you move
that directory or switch to a different Windows account, reconnect Twitch in
the new profile. Local clip saving works without a Twitch account.

An existing plain-text token is not used until its protected replacement has
been saved. If the file cannot be read or the old token cannot be protected,
FastClipper keeps that original. Restore access and restart the app to retry. A
protected but unavailable record is retained when changing other settings; a
successful browser sign-in replaces it. On platforms without Windows DPAPI,
FastClipper does not accept or persist a Twitch token.

FastClipper can still use an existing connection with its original client ID.
When that connection expires, use **Sign in with Twitch** to reconnect.
You can also remove FastClipper from [your Twitch connections](https://www.twitch.tv/settings/connections).

Copying a legacy TwitchClipper profile writes only the protected destination
config. After that copy is committed, FastClipper also attempts to protect the
old config in place. Old settings backups and crash leftovers are not copied,
but are not deleted either. DPAPI does not erase historical disk copies. If a
previous config or backup containing a token was shared or exposed, revoke it
in Twitch and connect with a new one.
