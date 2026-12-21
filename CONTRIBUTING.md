# Contributing

Start with [AGENTS.md](AGENTS.md). Local navigation needs Python 3.11+ and Git;
it does not install dependencies or send source to a service.

```sh
python3 scripts/dev.py areas
python3 scripts/dev.py context dns
python3 scripts/dev.py symbols lookup --path udp-agent/
python3 scripts/dev.py read udp-agent/src/dns.rs --symbol Resolver.lookup
python3 scripts/dev.py checks --changed --base origin/main
```

On Windows use `py -3` instead of `python3`. Commands work from any directory
inside the checkout. `checks` prints a plan; it never runs tests or deployments.
Read the relevant code and callers before changing it, then run appropriate
checks. Full commands and platform requirements: [development workflow](docs/development/WORKFLOW.md).
Navigation design and limits: [developer guide](docs/development/README.md).

For a fresh desktop UI checkout: `npm ci && npm run build`. For the complete
native desktop app, build with feature `desktop-files`; it includes embedded SSH
and file operations. All clients and SSH checks use Rust Core for TCP, UDP and
server chains. Keep the final server agent compatible with the client.

Keep changes focused. Never commit private keys, tokens, real server addresses,
local configs or generated build artifacts. Include verification and platform
limits in review notes. Update map anchors when renaming/moving entry points.
Do not publish a release or change a live VPS unless the task authorizes it.
