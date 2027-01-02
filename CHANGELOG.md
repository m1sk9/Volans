# Changelog

## [0.6.0](https://github.com/m1sk9/Volans/compare/v0.5.0...v0.6.0) (2027-01-02)


### Features

* keep hidden books out of the lists and the search ([#19](https://github.com/m1sk9/Volans/issues/19)) ([9bf7749](https://github.com/m1sk9/Volans/commit/9bf77491027ee7bd34747e65adb21649dbf57ef5)), refs [#18](https://github.com/m1sk9/Volans/issues/18)
* **web:** hide and show books and authors from the lists ([#20](https://github.com/m1sk9/Volans/issues/20)) ([0f09acc](https://github.com/m1sk9/Volans/commit/0f09accbb5b86e055eb8bad31af736cd73a08876)), refs [#18](https://github.com/m1sk9/Volans/issues/18)
* **web:** include hidden books in a search on request ([#21](https://github.com/m1sk9/Volans/issues/21)) ([62d174b](https://github.com/m1sk9/Volans/commit/62d174bfcbd2972effcadcacf231250597ed7b39)), refs [#18](https://github.com/m1sk9/Volans/issues/18)

## [0.5.0](https://github.com/m1sk9/Volans/compare/v0.4.0...v0.5.0) (2026-12-31)


### Features

* show the first page of PDFs as their cover ([#16](https://github.com/m1sk9/Volans/issues/16)) ([436a804](https://github.com/m1sk9/Volans/commit/436a804a13d5c96407738779b79cba1080f28567))

## [0.4.0](https://github.com/m1sk9/Volans/compare/v0.3.0...v0.4.0) (2026-12-29)


### Features

* **web:** add a button that returns to the top of long lists ([#14](https://github.com/m1sk9/Volans/issues/14)) ([497b52c](https://github.com/m1sk9/Volans/commit/497b52ce0f77cdfded7026b1e2be5b980a93c565))

## [0.3.0](https://github.com/m1sk9/Volans/compare/v0.2.0...v0.3.0) (2026-12-28)


### Features

* return from books and searches to where the list was ([#12](https://github.com/m1sk9/Volans/issues/12)) ([c8e8692](https://github.com/m1sk9/Volans/commit/c8e86922cfade799d6eadde9f3a61e03f3d569d2))

## [0.2.0](https://github.com/m1sk9/Volans/compare/v0.1.0...v0.2.0) (2026-12-28)


### Features

* browse the library by author and return from books to the search results ([#9](https://github.com/m1sk9/Volans/issues/9)) ([2f0ae54](https://github.com/m1sk9/Volans/commit/2f0ae5432c3a720e770ea8a67332796f41fb9939))


### Bug Fixes

* keep memory from piling up while making covers ([#10](https://github.com/m1sk9/Volans/issues/10)) ([bc39527](https://github.com/m1sk9/Volans/commit/bc39527fe5ef65a1a561f08f824e8db966b8b240))

## 0.1.0 (2026-12-28)


### ⚠ BREAKING CHANGES

* the command is now `volans`, and the state is read from `volans.db`. Rename `shelf.db` in the data folder while the viewer is stopped, or reading positions start empty.
* **library:** the database moves to version 3, which earlier builds refuse to open.
* **reader:** /api/works/{id} no longer returns `direction`, and /api/works/{id}/progress refuses it.

### refactor

* rename the project to Volans ([3fe1380](https://github.com/m1sk9/Volans/commit/3fe1380a36b17169a76f33810301f287aa4fb5b2))


### Features

* **library:** take PDFs in as works ([b014896](https://github.com/m1sk9/Volans/commit/b014896a3b9c6e2848702df1fe78a372cb58fff5))
* publish container images for each release and use the device's fonts in place of Liberation Sans ([#1](https://github.com/m1sk9/Volans/issues/1)) ([275221d](https://github.com/m1sk9/Volans/commit/275221d865f84e48f872add55887dbf4578e13a8))
* **reader:** add the browser side of the image reader ([d5066bd](https://github.com/m1sk9/Volans/commit/d5066bda10d75402bed2d34872ba2d88040b2a02))
* **reader:** fix every work to right-bound ([3452b7d](https://github.com/m1sk9/Volans/commit/3452b7d72054cd3f011436c51da1a56827a2f5fd))
* **reader:** show PDFs and spreads, and turn pages by swiping ([da038e3](https://github.com/m1sk9/Volans/commit/da038e388f2683a0e7d6665f0a92fdc4706dd66f))
* **scan:** read a library folder into works and pages ([9de307f](https://github.com/m1sk9/Volans/commit/9de307f6c56a6b55637708082025e31067116f28))
* **search:** find works and pages by name ([2c86506](https://github.com/m1sk9/Volans/commit/2c86506b3a44fbce02ab2da94819168ca2a919d0))
* **server:** serve the list and the reader on 127.0.0.1 ([943aba7](https://github.com/m1sk9/Volans/commit/943aba7bf5d00e1b74d14e20a889d56294ea2a83))
* show the interface, messages and documents in English ([#8](https://github.com/m1sk9/Volans/issues/8)) ([21f9e8c](https://github.com/m1sk9/Volans/commit/21f9e8c22f06eb50550339b3186eca401ba8510f))
* **store:** keep works and reading positions in SQLite ([f3d963f](https://github.com/m1sk9/Volans/commit/f3d963f263e93bbb40484081064113ace8346deb))
* **thumb:** serve covers as small JPEGs kept in the data folder ([91260e1](https://github.com/m1sk9/Volans/commit/91260e1206f4673001f51e0c57cbde4f0781ed4e))
* verify Cloudflare Access tokens so that Volans can listen beyond 127.0.0.1 ([#3](https://github.com/m1sk9/Volans/issues/3)) ([d077d8b](https://github.com/m1sk9/Volans/commit/d077d8b4b2292d4277800b046b61bac4ed962fbb))
* **web:** hang covers on the list and clear the reader for the picture ([7996dc3](https://github.com/m1sk9/Volans/commit/7996dc363993035249b4d3ede788c0f501aa735b))


### Bug Fixes

* **reader:** keep memory from growing while reading a large PDF ([766d45d](https://github.com/m1sk9/Volans/commit/766d45d236be2def6073a537956463d7294d20b6))


### Miscellaneous

* add renovate configuration ([#4](https://github.com/m1sk9/Volans/issues/4)) ([5a907f5](https://github.com/m1sk9/Volans/commit/5a907f5010ea7ba8e0817d28abc8cacc9ebc6249))
* **deps:** update rust crate tokio to v1.55.0 ([#7](https://github.com/m1sk9/Volans/issues/7)) ([16d3b44](https://github.com/m1sk9/Volans/commit/16d3b44985b47a8aa58fd043976840885ce3e73c))
* **examples:** add a PDF to the sample library ([9eceee9](https://github.com/m1sk9/Volans/commit/9eceee9b939515c42edd0890ce651b65671481d6))
* **examples:** make the sample library without Node.js ([7a1c3c1](https://github.com/m1sk9/Volans/commit/7a1c3c1a21ea6493c0b4f11cbc9da8b2c72aa8de))
* start the repository ([5da6d86](https://github.com/m1sk9/Volans/commit/5da6d8697f3d4d176479f4a8ff2ff6ff9f16e4d5))
* **tools:** add a generator for a sample library ([4f31cbb](https://github.com/m1sk9/Volans/commit/4f31cbb09b25294de324bd0cefd1c446dae34a23))
