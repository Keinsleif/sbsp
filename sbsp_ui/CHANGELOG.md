# Changelog
All notable changes to this project will be documented in this file. See [conventional commits](https://www.conventionalcommits.org/) for commit guidelines.

- - -
## [ui-3.1.0](https://github.com/Keinsleif/sbsp/compare/5bc0179a7cd49df8187a55081e8903f2caf73c44..ui-3.1.0) - 2027-01-02

### Features

- api version negotiating (#258) - ([e270d8a](https://github.com/Keinsleif/sbsp/commit/e270d8a08ea10ffe89ea2c18ff805b28c7cdc5ee)) - [@Keinsleif](https://github.com/Keinsleif)

### Bug Fixes

- (**ui**) close dialog on model & selection reset (#268) - ([ad44ba7](https://github.com/Keinsleif/sbsp/commit/ad44ba7ff480f220b6ae74cab54dd1cc59a6c265)) - [@Keinsleif](https://github.com/Keinsleif)
- review findings (#265) - ([1fc1457](https://github.com/Keinsleif/sbsp/commit/1fc1457eb49ffb6c7f9b9e7be72606d1d3450a7c)) - [@Keinsleif](https://github.com/Keinsleif)
- api state sync & connection rework (#257) - ([5bc0179](https://github.com/Keinsleif/sbsp/commit/5bc0179a7cd49df8187a55081e8903f2caf73c44)) - [@Keinsleif](https://github.com/Keinsleif)

### Build system

- fix permission & tool warnings (#262) - ([c252f2b](https://github.com/Keinsleif/sbsp/commit/c252f2b1ba0ec18eb1c7c492dc18a3bfb35edcdb)) - [@Keinsleif](https://github.com/Keinsleif)

### Refactoring

- client abstraction (#266) - ([c72479c](https://github.com/Keinsleif/sbsp/commit/c72479cae24d88c0d5ca0ed670eb68973c963ff4)) - [@Keinsleif](https://github.com/Keinsleif)

### Miscellaneous Chores

- update deps (#263) - ([aaef82e](https://github.com/Keinsleif/sbsp/commit/aaef82e62ff14b6929da899c31744727ce953613)) - [@Keinsleif](https://github.com/Keinsleif)

### Core changes

#### Features

- (**backend**) float deserializer types for Pan, EasingPower and DurationRange (#267) - ([9640a1d](https://github.com/Keinsleif/sbsp/commit/9640a1d329c454adcf570201f9ef4322d825a8a1)) - [@Keinsleif](https://github.com/Keinsleif)
- (**backend**) use Duration and Decibels types in API (#261) - ([72de42e](https://github.com/Keinsleif/sbsp/commit/72de42e1697cf556bfffad44ee70209c54853707)) - [@Keinsleif](https://github.com/Keinsleif)
- (**backend**) binary data format api (#259) - ([1f3e5fc](https://github.com/Keinsleif/sbsp/commit/1f3e5fc807e479deb252a6a215bfd7530db470b0)) - [@Keinsleif](https://github.com/Keinsleif)

- - -

## [ui-3.0.0](https://github.com/Keinsleif/sbsp/compare/c7331d653fd4ebd6a44c29470add749738f0f4dd..ui-3.0.0) - 2026-12-06

### Features

- (**ui**) resize the number, pre-wait and duration columns of the cuelist (#246) - ([c1485d4](https://github.com/Keinsleif/sbsp/commit/c1485d431bf09571254f59e2909d63153c3c508f)) - [@Keinsleif](https://github.com/Keinsleif), Claude
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase6 - build & deployment (#244) - ([dc52c7b](https://github.com/Keinsleif/sbsp/commit/dc52c7b1af3bccd4e198ff1cc130a3da3e6f8abc)) - [@Keinsleif](https://github.com/Keinsleif), Claude
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase5 - ui entrypoint & app (#243) - ([699ecc5](https://github.com/Keinsleif/sbsp/commit/699ecc5c057ed8d7ad6a52e1bb7d9f3732e13e96)) - [@Keinsleif](https://github.com/Keinsleif)
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase4b - ui dialogs (features/dialog) (#242) - ([dbfaabe](https://github.com/Keinsleif/sbsp/commit/dbfaabe99cd6fd5d51c2079778ea440a7e165e9e)) - [@Keinsleif](https://github.com/Keinsleif)
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase4a - ui parts (features) (#241) - ([35d8687](https://github.com/Keinsleif/sbsp/commit/35d8687ce733e1156ae1a07807027512f0ec8ef6)) - [@Keinsleif](https://github.com/Keinsleif)
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase3 - widgets & backend wire (#240) - ([fcb8792](https://github.com/Keinsleif/sbsp/commit/fcb8792c38afac3af9728da901fdcd0fe1f50701)) - [@Keinsleif](https://github.com/Keinsleif), Claude
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase2 - setup sbsp_ui crate (#239) - ([5d2037f](https://github.com/Keinsleif/sbsp/commit/5d2037f828c99a788f34e212faa1f612dd4eef68)) - [@Keinsleif](https://github.com/Keinsleif)
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase1 - prepare sbsp_backend for sbsp_ui (#238) - ([b80a8f4](https://github.com/Keinsleif/sbsp/commit/b80a8f43700b0668aaa483fea6b4b0ca3edab716)) - [@Keinsleif](https://github.com/Keinsleif)
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase0 - cleanup old (#237) - ([bdc7f47](https://github.com/Keinsleif/sbsp/commit/bdc7f470422239980442c04ec02aa06bb8b2e37e)) - [@Keinsleif](https://github.com/Keinsleif)

### Bug Fixes

- (**ui**) mobile UI look & behavior (#252) - ([34dc1bf](https://github.com/Keinsleif/sbsp/commit/34dc1bffd4bc3e9d8eaf7876cbe5454a3057ada3)) - [@Keinsleif](https://github.com/Keinsleif)

### Refactoring

- deslop AI generated code (#248) - ([4295636](https://github.com/Keinsleif/sbsp/commit/4295636b9e312c48df3bfaec2f4a5a9bd7e58e5e)) - [@Keinsleif](https://github.com/Keinsleif)

### Miscellaneous Chores

- update deps (#253) - ([636698d](https://github.com/Keinsleif/sbsp/commit/636698da6a118ddc14b93b274d0979ae9f29a274)) - [@Keinsleif](https://github.com/Keinsleif)

### Core changes

#### Bug Fixes

- (**backend**) resume cue on execute (#235) - ([c7331d6](https://github.com/Keinsleif/sbsp/commit/c7331d653fd4ebd6a44c29470add749738f0f4dd)) - [@Keinsleif](https://github.com/Keinsleif)

- - -

Changelog generated by [cocogitto](https://github.com/cocogitto/cocogitto).