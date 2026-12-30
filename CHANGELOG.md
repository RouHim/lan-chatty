## [1.0.1](https://github.com/RouHim/lan-chatty/compare/v1.0.0...v1.0.1) (2026-12-30)


### Bug Fixes

* improve poll queries and CI reliability ([7219ac8](https://github.com/RouHim/lan-chatty/commit/7219ac8300ad0e85f5a63fb484b513212d84e282))

# 1.0.0 (2026-12-30)


### Bug Fixes

* crypto.randomUUID unavailable on plain HTTP (insecure context) broke SSE connect + state load; uuid fallback + optimistic own-message render + favicon ([3073080](https://github.com/RouHim/lan-chatty/commit/307308095bb7d2ec0bacd749bef2440f027ebf94))
* **release:** install pinned semantic-release plugins via extra_plugins ([5ed713a](https://github.com/RouHim/lan-chatty/commit/5ed713a239f2f47b2c90c372860618bca8a2d18e))


### Features

* **release:** semantic release pipeline with commitlint and ghcr container publish ([c488e43](https://github.com/RouHim/lan-chatty/commit/c488e431d1499ae0edd67a5bf2b56a4c29feefe1))
