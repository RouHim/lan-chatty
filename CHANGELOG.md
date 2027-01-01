# [2.4.0](https://github.com/RouHim/lan-chatty/compare/v2.3.0...v2.4.0) (2027-01-01)


### Features

* **chat:** add inline image messages ([#11](https://github.com/RouHim/lan-chatty/issues/11)) ([fabb68c](https://github.com/RouHim/lan-chatty/commit/fabb68c561696ecbbd01de85f679fb6404503b0b))

# [2.3.0](https://github.com/RouHim/lan-chatty/compare/v2.2.0...v2.3.0) (2027-01-01)


### Features

* **ui:** redesign interface as a gaming HUD ([#10](https://github.com/RouHim/lan-chatty/issues/10)) ([6e1e477](https://github.com/RouHim/lan-chatty/commit/6e1e477b03bdf648189eef7789fdb13922997707))

# [2.2.0](https://github.com/RouHim/lan-chatty/compare/v2.1.0...v2.2.0) (2027-01-01)


### Features

* **files:** make uploaded files world-readable and writable (0o777) ([921bee7](https://github.com/RouHim/lan-chatty/commit/921bee75e9072ba911947e77c6ad23e385d790ee))
* **files:** make uploaded files world-readable and writable (0o777) ([#8](https://github.com/RouHim/lan-chatty/issues/8)) ([090fd01](https://github.com/RouHim/lan-chatty/commit/090fd01c875fe399acf64e93589d1e43156a45cd))

# [2.1.0](https://github.com/RouHim/lan-chatty/compare/v2.0.0...v2.1.0) (2027-01-01)


### Features

* **files:** move shared files into a full-width view ([#6](https://github.com/RouHim/lan-chatty/issues/6)) ([96df576](https://github.com/RouHim/lan-chatty/commit/96df576b9d0f002b225af39dc2902329b40f6330))

# [2.0.0](https://github.com/RouHim/lan-chatty/compare/v1.0.1...v2.0.0) (2026-12-31)


* feat(files)!: add shared folder uploads and downloads ([b87a920](https://github.com/RouHim/lan-chatty/commit/b87a9202de7325878b3c3e5ee277226f555944ac))


### BREAKING CHANGES

* the container now runs as UID/GID 1000:1000.
Existing database and file bind mounts must be writable by that identity.

## [1.0.1](https://github.com/RouHim/lan-chatty/compare/v1.0.0...v1.0.1) (2026-12-30)


### Bug Fixes

* improve poll queries and CI reliability ([7219ac8](https://github.com/RouHim/lan-chatty/commit/7219ac8300ad0e85f5a63fb484b513212d84e282))

# 1.0.0 (2026-12-30)


### Bug Fixes

* crypto.randomUUID unavailable on plain HTTP (insecure context) broke SSE connect + state load; uuid fallback + optimistic own-message render + favicon ([3073080](https://github.com/RouHim/lan-chatty/commit/307308095bb7d2ec0bacd749bef2440f027ebf94))
* **release:** install pinned semantic-release plugins via extra_plugins ([5ed713a](https://github.com/RouHim/lan-chatty/commit/5ed713a239f2f47b2c90c372860618bca8a2d18e))


### Features

* **release:** semantic release pipeline with commitlint and ghcr container publish ([c488e43](https://github.com/RouHim/lan-chatty/commit/c488e431d1499ae0edd67a5bf2b56a4c29feefe1))
