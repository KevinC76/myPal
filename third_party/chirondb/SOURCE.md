# ChironDB, as bundled with myPal

The `chirondb` binary in the myPal installers is ChironDB 0.7.5, licensed AGPL-3.0-only
(`LICENSE`, `NOTICE`). myPal runs it as a separate program and talks to it over local HTTP.
myPal's own MIT license does not apply to it.

Source for the binary you received:

- https://github.com/Gaussian-id/ChironDB/tree/9cbdca6f2c641ff661212134489b5e494c918da2
- plus the changes in https://github.com/KevinC76/myPal/tree/v0.1.0/scripts/chirondb-patches,
  which modify ChironDB and are AGPL-3.0-only.

`scripts/build-chirondb.sh` builds the binary from these.
