# Security policy

PressJet renders documents from untrusted callers, so security reports are taken seriously.

## Reporting a vulnerability

Do not open a public issue. Report privately through
[GitHub security advisories](https://github.com/tonysantana1492/pressjet/security/advisories/new).
Include the version, a minimal request that reproduces the problem, and what an attacker gains.

You will get an answer within three working days, and a fix or mitigation plan within fourteen days
for confirmed issues. Reporters are credited in the advisory unless they prefer otherwise.

## Scope

In scope: anything that lets a request read files, reach the network, run code, escape a worker's
memory or time limits, affect another API key's requests, bypass authentication, origin or operation
rules, or crash the server process (not just a worker).

Out of scope: a single expensive request that stays within the configured limits, and attacks that
need control of the server's environment or key file.

## Supported versions

The latest minor release receives security fixes.
