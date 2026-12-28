---
issue: 10
date: 2026-12-28
paths: ["src/access.rs", "src/api/session.rs", "src/web.rs"]
---
# From the internet, one password asked by the whole https address

**Why**: Some boxes put their own address on what they forward: where a request comes from does not prove that it comes from the home. The other way round is safe: a public address is never the home, and is refused wherever no password is asked.

**Ruled out**: - Asking only addresses from outside: a box that hides them would open the home to anyone. - Argon2: one more dependency, when `ring` has PBKDF2. - A wait for each address: the same for all behind such a box.
