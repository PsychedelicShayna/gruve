# Voice Portal pairing v1

The desktop creates a short-lived invitation in a separate process. Existing
audio, input and clipboard listeners keep serving the installed phone. There
is no plaintext pairing endpoint and no change to their wire formats.

## Invitation

The QR contains the ASCII prefix `VP1:` immediately followed by a compact UTF-8
JSON object. Treat the QR as a temporary secret. Anyone who can scan it and
reach the pairing listener can redeem it while it remains valid.

| Field | Meaning |
| --- | --- |
| `hosts` | One to eight distinct numeric IPv4 or IPv6 addresses of the same computer, without brackets, zone IDs or link-local addresses |
| `port` | TCP port of the temporary pairing listener, 1–65535 |
| `pin` | SHA-256 of the server certificate's DER SubjectPublicKeyInfo, 64 lowercase hex characters |
| `code` | 32 random bytes, 64 lowercase hex characters |

The app may race TLS connections. Verify the pin before sending **any**
application bytes and send a redemption request on exactly one verified
connection. Use its address as the host for both services.

## Redemption

1. The phone sends the four ASCII bytes `VPP1` and the 64 ASCII characters
   of `code` without a delimiter.
2. The computer replies with `VPR1`, a four-byte unsigned big-endian length
   of at most 4096, and that many bytes of UTF-8 JSON.
3. On success the object contains `status` equal to `ok`, the numeric audio
   `port` and its `token` string. It includes both `input_port` and
   `input_token` only when input is enabled on the chosen address and the
   phone passes the existing input allow-list. The audio token also grants
   clipboard access if the host has enabled it.
4. After saving the settings the phone sends the four ASCII bytes `VPA1`.
   The desktop waits up to five seconds for this receipt. No receipt means
   delivery is uncertain. The code remains spent.

Rejections contain only `status`, one of `invalid`, `expired` or `used`.
A single redemption, 90 seconds elapsed, or five incorrect full requests
end the offer across **all** addresses. A closed listener may yield a
connection error instead of a rejection. Generate a fresh invitation to retry.
