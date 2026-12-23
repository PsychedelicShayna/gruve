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
| `hosts` | Ordered array of one to eight distinct strings, each a numeric IPv4 or IPv6 address for the same computer. Omit brackets, zone IDs and link-local addresses. |
| `port` | Integer TCP port of the temporary pairing listener, 1–65535 |
| `pin` | String of 64 lowercase hex characters for the SHA-256 of the server certificate's DER SubjectPublicKeyInfo |
| `code` | String of 64 lowercase hex characters encoding 32 random bytes |

The computer lists addresses configured for input first. The app can start
TLS connections in that order, giving each route a head start before trying
the next. Verify the pin before sending **any** application bytes and send
a redemption request on exactly one verified connection. Use its address as
the host for both services. Close the remaining connections without sending
a request. An incomplete request spends no attempts.

## Redemption

1. The phone sends the four ASCII bytes `VPP1` and the 64 ASCII characters
   of `code` without a delimiter. The TLS handshake and complete request
   share a four-second deadline.
2. The computer replies with `VPR1`, a four-byte unsigned big-endian length
   of at most 4096, and that many bytes of UTF-8 JSON.
3. On success the object contains `status` equal to `ok`, the numeric audio
   `port` and its `token` string. It includes both `input_port` and
   `input_token` only when input is enabled on the chosen address and the
   phone passes the existing input allow-list. The audio token also grants
   clipboard access if the host has enabled it. The pairing process starts
   with an empty DNS cache. If the phone's allow-listed name cannot be
   resolved, it omits the input settings unless another entry matches.
4. After saving the settings the phone sends the four ASCII bytes `VPA1`.
   The desktop waits up to five seconds for this receipt. No receipt means
   delivery is uncertain. The code remains spent.

Rejections contain only `status`, one of `invalid`, `expired` or `used`.
The first redemption, 90 seconds elapsed or five incorrect full requests
end the offer across **all** addresses. A phone that claims the offer just
before expiry still gets the full receipt window. A closed listener may yield a
connection error instead of a rejection. Generate a fresh invitation to retry.

## Individual credentials

A configured phone registry changes credential issuance only. The QR and the
reply fields stay the same. A successful claim records the phone before the
reply is sent. A storage failure rejects the claim. A lost receipt leaves the
entry in place because the phone may already have saved its credentials.

The generated audio token is the ASCII prefix `vp1_` followed by 21 random
bytes encoded as 28 unpadded Base64URL characters. When issued, the input
token is a separate 16 random bytes encoded as 32 lowercase hex characters.
Both fit the existing 32-byte authentication fields exactly.

To match a managed pairing on screen, take the first 16 lowercase hexadecimal
characters of SHA-256 over the ASCII string `voiceportal-phone-id-v1:`
followed immediately by the complete generated audio token. Use the ID for
display only. Never derive or display an ID for manually entered credentials.
