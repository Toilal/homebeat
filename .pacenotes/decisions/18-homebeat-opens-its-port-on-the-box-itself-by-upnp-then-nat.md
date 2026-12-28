---
issue: 18
date: 2026-12-28
paths: ["src/gateway"]
---
# homebeat opens its port on the box itself, by UPnP then NAT-PMP

**Why**: Opening the port is the step most likely to stop whoever sets homebeat up, and each box has its own interface for it. Most speak UPnP IGD, others NAT-PMP: a few short requests, through the `http` client already there.

**Ruled out**: - A crate such as `igd-next`: an XML reader and another `http` client, without NAT-PMP. - PCP: rare on boxes, which mostly speak another one too. - The API of each brand of box: one by one, with a sign-in each. - Listening to any device that says it is a gateway: one could pass for the box.
