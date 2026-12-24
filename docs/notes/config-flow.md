# Creating a remote through the API (rclone 1.74.3)

1. `config/create` with `opt.nonInteractive: true`. For `drive` the reply holds `State: "*oauth-islocal,teamdrive,,"` and an `Option` (`config_is_local`, bool) to show as a question.
2. Send `config/update` with `opt: { nonInteractive, continue: true, state, result }`.
3. Answering `false` leads to `State: "*oauth-authorize,teamdrive,,"` asking for a pasted `config_token`.
4. Remotes with no questions (`alias`, `crypt`) return an empty `State`. Passwords need `opt.obscure: true`.

The remote is written to `rclone.conf` at step 1, even if the type does not exist. Cancel must delete it, but only if we created it.

**Still open:** answering `true` opens a browser and needs a person's account. Check that sign-in completes and that a pending one can be cancelled.
