# Changelog
All notable changes to this project will be documented in this file. See [conventional commits](https://www.conventionalcommits.org/) for commit guidelines.

- - -
## [backend-2.1.0](https://github.com/Keinsleif/sbsp/compare/5bc0179a7cd49df8187a55081e8903f2caf73c44..backend-2.1.0) - 2027-01-02

### Features

- api version negotiating (#258) - ([e270d8a](https://github.com/Keinsleif/sbsp/commit/e270d8a08ea10ffe89ea2c18ff805b28c7cdc5ee)) - [@Keinsleif](https://github.com/Keinsleif)

### Bug Fixes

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

## [backend-2.0.0](https://github.com/Keinsleif/sbsp/compare/c7331d653fd4ebd6a44c29470add749738f0f4dd..backend-2.0.0) - 2026-12-06

### Features

- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase6 - build & deployment (#244) - ([dc52c7b](https://github.com/Keinsleif/sbsp/commit/dc52c7b1af3bccd4e198ff1cc130a3da3e6f8abc)) - [@Keinsleif](https://github.com/Keinsleif), Claude
- ![BREAKING](https://img.shields.io/badge/BREAKING-red) iced migration Phase3 - widgets & backend wire (#240) - ([fcb8792](https://github.com/Keinsleif/sbsp/commit/fcb8792c38afac3af9728da901fdcd0fe1f50701)) - [@Keinsleif](https://github.com/Keinsleif), Claude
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

## backend-1.9.0 - 2026-10-25
#### Features
- (**backend**) auth retry limit by ip (#230) - (982df94) - *Keinsleif*
- stop after fade complete for Fade cue (#228) - (dce4cfa) - *Keinsleif*
- add soft&hard stop command and hotkey (#226) - (671cc21) - *Keinsleif*
#### Bug Fixes
- (**backend**) server xff header ip extraction order (#233) - (cbe8514) - *Keinsleif*
- (**backend**) device config selection logic (#227) - (528c363) - *Keinsleif*

- - -

## backend-1.8.0 - 2026-10-08
#### Features
- (**backend**) opus codec support (#219) - (99f1568) - *Keinsleif*
- (**backend**) cache persistenance (#215) - (2147745) - *Keinsleif*
#### Bug Fixes
- (**backend**) processor tasks management (#214) - (d6348ce) - *Keinsleif*
#### Performance Improvements
- (**backend**) audio source iterator (#211) - (eb550c9) - *Keinsleif*

- - -

## backend-1.7.1 - 2026-09-23
#### Bug Fixes
- (**backend**) reporting ignored errors on backend (#201) - (c50b623) - *Keinsleif*
- (**backend**) file write TOCTOU (#198) - (4b020b9) - *Keinsleif*
- (**backend**) rodio version to latest stable commit to update cpal (#196) - (656ab13) - *Keinsleif*
- apply code quality fixes prior to release (#208) - (aa0dacd) - *Keinsleif*
- preserve backend model state during updates and prevent cue graph cycles (#205) - (d4ec96d) - *Keinsleif*
- unwrap panic on backend tasks (#199) - (03dadfc) - *Keinsleif*
- executor chain history leaking (#195) - (4bb4fc5) - *Keinsleif*
#### Tests
- (**backend**) fix cuelistupdated event detection (#209) - (7b43976) - *Keinsleif*
- (**backend**) add lacking test cases (#206) - (4fff6b4) - *Keinsleif*
#### Refactoring
- manager event sending (#197) - (a15c7b7) - *Keinsleif*
- playback engine (#194) - (d761cd9) - *Keinsleif*
- data models (#193) - (7b14232) - *Keinsleif*

- - -

## backend-1.7.0 - 2026-09-03
#### Features
- (**backend**) server binary improvement (#175) - (5fe176e) - *Keinsleif*
#### Bug Fixes
- (**backend**) simple verify for import_destination (#191) - (8e3f785) - *Keinsleif*
- (**backend**) model manager tests and import process (#187) - (98d2ff9) - *Keinsleif*
- (**backend**) controller tests (#186) - (6e5f4c3) - *Keinsleif*
- (**backend**) asset processor behavior (#185) - (487e5fd) - *Keinsleif*
- (**backend**) api client error handling (#184) - (f7add87) - *Keinsleif*
- semaphore acquire timing (#190) - (12ab88a) - *Keinsleif*
- connect & auth loop without timeout (#189) - (b3215bc) - *Keinsleif*
- copy assets process (#188) - (8005a97) - *Keinsleif*
- audio device config selecting (#179) - (cce1f7d) - *Keinsleif*
#### Refactoring
- (**backend**) type_export feature flags (#183) - (62e21bf) - *Keinsleif*

- - -

## backend-1.6.0 - 2026-08-04
#### Features
- cursor advance logic (#164) - (dbed47c) - *Keinsleif*
#### Bug Fixes
- (**backend**) group stop behavier (#161) - (a82e8f9) - *Keinsleif*
- hard stop all on load and reset ShowModel (#171) - (e28f164) - *Keinsleif*
- backend file enumerate logic (#168) - (86a70d4) - *Keinsleif*
#### Refactoring
- (**backend**) stack based executor logic (#151) - (e6f85b3) - *Keinsleif*
- decrease deps (#166) - (1589283) - *Keinsleif*
- rm remote lock_cursor_to_selection option (#165) - (5887441) - *Keinsleif*
- crate separation & dependency management (#162) - (26d5a46) - *Keinsleif*
- playback cursor logic migration (#160) - (323ad08) - *Keinsleif*
#### Style
- (**backend**) apply clippy suggestion for format! argument (#155) - (a89ae18) - *Keinsleif*

- - -

## backend-1.5.5 - 2026-07-19
#### Bug Fixes
- (**backend**) executor logic (#146) - (9548ff3) - *Keinsleif*
- (**backend**) cue chain with group (#138) - (b0662ce) - *Keinsleif*
#### Refactoring
- (**backend**) extract hard stop as command to clarify function (#137) - (394c3af) - *Keinsleif*
- InsertPosition variant (#136) - (f3fc907) - *Keinsleif*

- - -

## backend-1.5.4 - 2026-07-06
#### Bug Fixes
- (**backend**) add hostname logic for macOS (#121) - (ede41bc) - *Keinsleif*
- (**backend**) event & state logic (#120) - (2b21472) - *Keinsleif*
- (**frontend**) prebump minor checks (#129) - (41a1f4d) - *Keinsleif*
- (**frontend**) fix prebump checks error (#127) - (943ba7e) - *Keinsleif*
#### Continuous Integration
- fix tests & workflow configs (#124) - (9da1d81) - *Keinsleif*

- - -

## backend-1.5.3 - 2026-06-22
#### Bug Fixes
- (**backend**) next cue resolution logic for flatten cue model (#110) - (73d7415) - 近藤 和人
- StopAll, PauseAll, ResumeAll not working correctly with Group cue (#103) - (c176e2f) - *Keinsleif*
#### Tests
- (**backend**) fix broken tests & add next cue resolution test (#112) - (2accb28) - 近藤 和人
#### Refactoring
- flat cue structure on communication format (#108) - (3722b48) - 近藤 和人

- - -

Changelog generated by [cocogitto](https://github.com/cocogitto/cocogitto).