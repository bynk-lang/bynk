---
level: patch
changelog: A test case no longer hangs when it observes a capability call (`expect … called`) after a `within` timed out on a stub one provider down; a case whose virtual-time clock can no longer move now fails after 30 seconds with the state it is stuck in, instead of waiting for ever
---
