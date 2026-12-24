# Creating a remote through the API (rclone 1.74.3)

1. `config/create` with `opt.nonInteractive: true`. For `drive` the reply holds `State: "*oauth-islocal,teamdrive,,"` and an `Option` (`config_is_local`, bool) to show as a question.
2. Send `config/update` with `opt: { nonInteractive, continue: true, state, result }`.
3. Answering `false` leads to `State: "*oauth-authorize,teamdrive,,"` asking for a pasted `config_token`.
4. Remotes with no questions (`alias`, `crypt`) return an empty `State`. Passwords need `opt.obscure: true`.

The remote is written to `rclone.conf` at step 1, even if the type does not exist. Cancel must delete it, but only if we created it.

## Signing in

Remotarium always answers `false` to `config_is_local`, then runs `rclone authorize TYPE --auth-no-open-browser` itself and passes the token back as `config_token`. Stopping that process frees port 53682, so a sign-in can be abandoned. The client ID and secret go in as `RCLONE_{PREFIX}_{OPTION}` environment variables; rclone uses them for the sign-in address, and they stay out of the process list.

- rclone 1.76.1 first asks `config_shared_client_id` for Google Drive: its shared client ID stops working during 2026. Unknown questions like this are shown as they come.
- Editing a signed-in remote asks `config_refresh_token`.
- Call `fscache/clear` after a change, or rclone keeps using the old settings.

**Still open:** completing a sign-in with a real account.
