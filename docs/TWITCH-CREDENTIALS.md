# Twitch account storage

FastClipper stores the Twitch account as a Windows Data Protection API (DPAPI)
record for the current Windows user. The access token, login and client ID are
inside the versioned record, not plain text in settings. This protects the
token at rest; it does not protect against software already running as the same
Windows user. The record is also bound to the profile directory. If you move
that directory or switch to a different Windows account, reconnect Twitch in
the new profile. Local clip saving works without a Twitch account.

An existing plain-text token is not used until its protected replacement has
been saved. If the file cannot be read or the old token cannot be protected,
FastClipper keeps that original. Restore access and restart the app to retry. A
protected but unavailable record is retained when changing other settings; a
successful manual connection replaces it. On platforms without Windows DPAPI,
FastClipper does not accept or persist a Twitch token.

Copying a legacy TwitchClipper profile writes only the protected destination
config. After that copy is committed, FastClipper also attempts to protect the
old config in place. Old settings backups and crash leftovers are not copied,
but are not deleted either. DPAPI does not erase historical disk copies. If a
previous config or backup containing a token was shared or exposed, revoke it
in Twitch and connect with a new one.
