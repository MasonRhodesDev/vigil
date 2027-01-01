%bcond_without check

Name:           vigil
Version:        0.5.3
Release:        1%{?dist}
Summary:        Compositor-less greetd greeter and matching session lockscreen
License:        GPL-3.0-only
URL:            https://github.com/MasonRhodesDev/vigil
Source0:        %{url}/archive/v%{version}/%{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  cargo-rpm-macros >= 24
BuildRequires:  systemd-rpm-macros
BuildRequires:  libseat-devel
BuildRequires:  libinput-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  systemd-devel
BuildRequires:  libdrm-devel
BuildRequires:  mesa-libgbm-devel
BuildRequires:  pam-devel
BuildRequires:  clang-devel
BuildRequires:  fontconfig-devel
%if %{with check}
BuildRequires:  /usr/bin/dbus-daemon
BuildRequires:  libwayland-client
%endif
Requires:       greetd
Requires:       hwdata
Requires:       libwayland-client.so.0()(64bit)
Requires(pre):  shadow-utils
Provides:       group(monitor-profiles)

%description
vigil is a multi-monitor, themeable greetd greeter that renders directly on
KMS/DRM — no compositor in the login path — plus vigil-lock, a session
lockscreen speaking ext-session-lock-v1 that shares the greeter's theme,
config, and auth seams. One Rust binary per surface, Slint scenes per
output, runtime .slint themes with a compiled-in fallback.

%prep
%autosetup -p1 -a1
%cargo_prep -v vendor
cfg=.cargo/config.toml
[ -f "$cfg" ] || cfg=.cargo/config
cat vendor-git-sources.toml >> "$cfg"

%build
%cargo_build
%{cargo_license_summary}
%{cargo_license} > LICENSE.dependencies

%install
# %%check runs after this and rebuilds target/release, not target/rpm, but
# the library is checked before it can ship. Debug info and vendored
# sources name the build tree, so only the target dir is forbidden.
packaging/check-ffi-helper-path target/rpm/libvigil_scene_ffi.so "$PWD/target"
install -Dpm0755 target/rpm/vigil %{buildroot}%{_bindir}/vigil
install -Dpm0755 target/rpm/vigil-lock %{buildroot}%{_bindir}/vigil-lock
install -Dpm0755 target/rpm/vigil-sim %{buildroot}%{_bindir}/vigil-sim
install -Dpm0755 target/rpm/vigil-unlock %{buildroot}%{_bindir}/vigil-unlock
install -Dpm0644 dist/vigil-unlock.8 %{buildroot}%{_mandir}/man8/vigil-unlock.8

install -Dpm0755 target/rpm/vigil-scene %{buildroot}%{_prefix}/lib/vigil/vigil-scene
install -Dpm0755 dist/setup-greetd %{buildroot}%{_prefix}/lib/vigil/setup-greetd
install -Dpm0644 dist/vigil.tmpfiles %{buildroot}%{_tmpfilesdir}/vigil.conf
sed -i 's/ :greeter :greeter / :greetd :greetd /' %{buildroot}%{_tmpfilesdir}/vigil.conf
install -Dpm0644 dist/vigil-lock.pam %{buildroot}%{_sysconfdir}/pam.d/vigil-lock
install -Dpm0644 dist/vigil.toml.example %{buildroot}%{_datadir}/vigil/vigil.toml.example
install -Dpm0644 themes/default/theme.slint %{buildroot}%{_datadir}/vigil/themes/default.slint
install -d %{buildroot}%{_datadir}/vigil/slint-kit/ui
install -pm0644 themes/kit/ui/*.slint %{buildroot}%{_datadir}/vigil/slint-kit/ui/
install -d -m2775 %{buildroot}%{_sysconfdir}/monitor-profiles

%if %{with check}
%check
%cargo_test
%endif

%pre
getent group monitor-profiles >/dev/null || groupadd -r monitor-profiles || :

%post
%{_prefix}/lib/vigil/setup-greetd >/dev/null 2>&1 || :

%files
%license LICENSE LICENSE.dependencies
%doc README.md
%{_bindir}/vigil
%{_bindir}/vigil-lock
%{_bindir}/vigil-sim
%{_bindir}/vigil-unlock
%{_mandir}/man8/vigil-unlock.8*
%{_prefix}/lib/vigil/vigil-scene
%{_prefix}/lib/vigil/setup-greetd
%{_tmpfilesdir}/vigil.conf
%config(noreplace) %{_sysconfdir}/pam.d/vigil-lock
%{_datadir}/vigil/
%dir %attr(2775,root,monitor-profiles) %{_sysconfdir}/monitor-profiles

%changelog
* Fri Jan 01 2027 Mason Rhodes <mrhodesdev@gmail.com> - 0.5.3-1
- Security: the lock screen no longer writes a log record for each key
  press, and its records of password entry carry no exact times (#171,
  #176). The passwords themselves were never in the log.
- Update zbus, the D-Bus library, for RUSTSEC-2026-0752. It concerns programs
  that offer D-Bus services, and vigil only calls them (#168).

* Tue Dec 29 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.5.2-1
- Security: update zbus, the D-Bus library, for RUSTSEC-2026-0740. Another
  local account could cut the greeter or the lock screen off from system
  messages, or make it use much memory. The session stayed locked (#163).

* Mon Dec 28 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.5.1-2
- Require libwayland-client, which vigil-lock loads at run time. The package
  tests need it too, so 0.5.1-1 did not build for Fedora.

* Mon Dec 28 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.5.1-1
- Security: update zbus, the D-Bus library, for RUSTSEC-2026-0724. Another
  local account could cut the greeter or the lock screen off from system
  messages. The session stayed locked (#159).
- Security: update serde_json and url for RUSTSEC-2026-0592,
  RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659 (#158).
- vigil-lock --wait moves the lock screen into its own systemd scope, so a
  stop or restart of the program that started it, such as an idle daemon,
  no longer kills the lock screen and leaves the session locked with nothing
  to unlock it (#158).
- The lock screen clock turns as each minute starts, where it could be up to
  59 seconds late, and follows a time zone change made while locked (#153).
- The lock screen draws at most once a frame, so it redraws far less while
  it checks a password (#153).

* Thu Nov 19 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.5.0-1
- Automatic login needs one Enter after the upgrade. The greeter opens no
  PAM conversation until Enter, so Esc or a user switch before a submit no
  longer counts in pam_faillock; a user is opened unasked only after a
  sign-in in which PAM asked nothing (#127).
- Security: act on logind and portal signals only from the bus name's
  owner; a forged logind Unlock from any local account unlocked vigil-lock
  (#133).
- Security: vigil-lock acts on a logind Unlock only when root asked for it.
  sudo vigil-unlock <session|user> writes a short-lived root token and asks
  logind to unlock; a plain loginctl unlock-session no longer unlocks
  vigil-lock (#148).
- Security: logging never panics or blocks, so a full disk or a stalled or
  readerless stderr no longer stops vigil-lock from locking. Every control
  character is escaped, a backslash is doubled, and a line over 2048 bytes
  ends in trunc=1 (#139).
- Security: an attack harness in CI, and its fixes. A lock request during an
  unlock is no longer told "locked"; vigil-lock --wait now exits 1 when
  logind unlocks before the lock is confirmed. Oversized greetd replies are
  refused and greetd error text is escaped (#135).
- Security: credentials are typed as Secret and wiped, core dumps are
  refused, and a panic on any thread exits at once with status 101 (#134).
- Every greeter and lock control is reachable by keyboard, with a focus
  ring, a key hint, and a confirm before Restart and Shut Down (#131).
- vigil-lock keeps a refused password on screen over the re-ask (#145).
- Outputs missing from the monitor profile stay reachable, and keyboard
  login is deterministic (#125). Software presents copy only damage and use
  a hardware cursor plane (#126). The splash logo sits on the boot scene's
  logo rect (#130).
- New vigil-scene crate, CLI and C ABI library draw the boot scene. Both
  packages install the sandboxed helper at /usr/lib/vigil/vigil-scene; a
  crashing logo is a refusal and a slow one is skipped for an hour
  (#136, #146).
- crates/vigil-log is MIT, so vigil-config can log through it; it links
  only libc.
- rustix 1.1.6 for RUSTSEC-2026-0486 (#137).

* Tue Nov 17 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.4.3-1
- GL renderer: ask EGL for a stencil buffer, so the clock's large glyphs
  draw as text instead of solid boxes (#105). Supersedes the unreleased 0.4.2.
- Software renderer: no longer panics when one output's wallpaper comes from
  the prepared cache and another's needs a decode from the same file.
- /var/lib/vigil ownership from the tmpfiles entry applies only at creation,
  so the account setup-greetd picks survives reboots and the greeter can
  save the remembered user and session again.
- Monitors are named the way Hyprland names them, so one profile matches
  both sides of login (#109).
- Boot: splash on every output, one cross-fade into the greeter, a rest
  frame after login, cached wallpaper scaling, and an opt-in exit holder
  (#111, #113, #114, #115, #116).
- Faster hand-off at login on the dumb-buffer path (#117).
- Automatic login pauses after three quick session crashes in a row (#120).
- vigil-login moves to zbus 6 (#112); dependency updates clear the
  pulldown-cmark advisories and the yanked async-executor.

* Tue Oct 13 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.4.1-1
- The default theme is laid out by output size (#100). The clock scales
  with the output and sits centered above a card sized to its content: an
  avatar with the user's initial, the name and a user cycler, the field with
  an inline Caps Lock chip, and one status line. The field shakes once on a
  failed attempt and a thin bar sweeps under it while a check runs. Session,
  banner and power share the footer, stacked and centered in portrait, and
  a flat scrim sits over the wallpaper. Themes may read two new optional
  inputs, user-initial and error-serial; the contract is otherwise unchanged
  and themes without them are unaffected.
- Over a native background the lock repaints and composites only the
  regions that changed instead of the whole output: at 4K a clock tick costs
  9.4ms instead of 49.6ms, and a keystroke 4.5ms (#100).
- A signal no longer kills the locker without closing its trace (#79, #98).
  SIGTERM, SIGINT and SIGHUP wake the event loop through a self-pipe and the
  lock exits through its normal path, so span_lines::exit closes every span
  and the lock.session record carries outcome=Terminated:<signal>. The exit
  code is 128 plus the signal number, exactly what a shell reported for a
  signal-killed locker before, so lock-cmd.sh is unchanged. The compositor
  session lock itself is untouched: nothing is sent, the connection closes,
  and ext-session-lock-v1 keeps the session locked. Nested scenario S10
  asserts the complete trace and the absence of any unlock.
- The lock formats its clock in process with strftime instead of forking
  /usr/bin/date once a minute for the life of every lock, and reports what
  a lock actually cost (wakes, frames, rate) on the way out (#69, #73).
- A present retry can no longer outlive the output it was scheduled for;
  output destroy and the unlock early return both prune it, and the retry
  scan derives its answer from live outputs, so a stale entry no longer
  spins the loop with a zero timeout (#70, #72).

* Thu Sep 04 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.4.0-1
- Security floor for the user overlay. ~/.config/vigil/config.toml is
  session-writable, and vigil-lock loaded it in place of the system
  config, so that file could set lock.grace_secs (an unlock-without-auth
  window) or lock.warning.wallpaper_hold_max_ms = 0 (wait for the
  wallpaper for ever instead of locking) and durably disarm the lock from
  inside the very session it guards. The user file is now a whitelisted
  cosmetic overlay MERGED onto the system config, not a replacement: theme,
  background, per-output and ramp-shape keys apply; grace_secs, the
  wallpaper-hold cap, the warning duration, cancel-on-motion and
  wallpaper_in_ms are system-config-only and refused with a named reason;
  greeter-scope keys are named and ignored. The behaviour change (merge,
  not replace) is why this is a minor bump.
- vigil-sim warning --config PATH previews the warning ramp against a real
  config, so an overlay's effect can be seen before it ships.
- crates/vigil-config is relicensed MIT (the workspace binaries stay
  GPL-3.0-only) so the MIT configurator can share the one parse-only crate;
  it links no GPL code.
* Thu Sep 04 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.3.6-1
- A correct password is no longer intermittently rejected. Every PAM
  worker shared one event channel with no attempt identity, so a
  superseded or detached worker's late "conversation failed" retired the
  LIVE attempt, cascading into repeated failures and a faillock lockout.
  Each attempt now owns its channel; a retired worker's events are
  unreachable. A conversation loss (vigil's own transport error, which
  pam_unix reports identically to a wrong password) is classified apart
  from a real denial and reopened quietly, never surfaced as a failure.
- The lockscreen now names a faillock lockout and counts down to release
  ("Account locked - try again in Nm Ss") instead of showing a bare
  authentication failure, read from the user's own faillock tally.
* Thu Sep 04 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.3.5-1
- The warn-to-lock handoff is one continuous image. The first lock frame
  was an opaque black placeholder (canvas.fill(0)) even though the fully
  rendered scene sat in the retained shadow; it is now the scene itself,
  with black only as the no-scene fallback (--no-warn/--immediate). A
  mixed-fractional-scale rebind path that could leave an output
  permanently black is fixed alongside.
- Frame-hash observability (VIGIL_FRAME_HASH=1): a stable FNV-1a of every
  committed buffer, emitted post-commit so the diagnostic cannot perturb
  the handoff it measures. The nested harness gains a locked-to-commit
  gate (stable at 2-4 ms) and a first-frame-not-black check - the
  assertion that actually detects this bug class.
* Wed Sep 03 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.3.4-1
- Unlock is instant and blur-free by default: the lock wallpaper is released
  the moment authentication succeeds, with no reveal fade, tint, or scheduled
  frames. Blur is now strictly the pre-lock warning (the frost ramp that
  signals the device is about to lock) and never touches unlock.
- The reveal is an opt-in modular slot: lock.transition.wallpaper_out_ms > 0
  fades the wallpaper out on unlock, and frost_out_ms > 0 adds a fading blur
  to it (both default off).
* Tue Aug 26 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.3.3-1
- A locked, idle session no longer burns CPU. present() acquired a wl_shm
  buffer before testing whether the scene was dirty and dropped it
  un-attached when it was not; the compositor answers every
  wl_buffer.destroy with delete_id, which wakes the event loop, which
  acquires another. Measured on mason-desktop at 38% of a core on average
  and 70% at peak while locked, with Hyprland paying another 24%, and
  nothing ever drawn. Presenters now ask whether an output owes a present
  before acquiring anything (desktop-commons ADR 0007); the greeter's own
  loop does the same.
- An element whose start keyframe can never resolve settles instead of
  rendering invisible for the whole lock while requesting a frame every
  33ms.

* Sat Aug 22 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.3.2-1
- singleton-guard resolves xdg-paths from crates.io; allow the desktop-commons git source in deny.toml.

* Sat Aug 22 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.3.1-1
- Depend on xdg-paths 0.2.0, slint-idle-runtime 0.2.0, and singleton-guard from desktop-commons (renamed crates).
- Nested lock-readiness harness: errexit-safe probe and S1 diagnostics.

* Thu Aug 20 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.3.0-1
- Add capture-free compositor frost warnings with tint-only fallback.
- Add cancelable idle policy, atomic session-lock handoff, and join IPC.
- Ship the safe in-session simulator for login, lock, and warning development.

* Thu Aug 20 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.16-1
- Vendor exact Cargo Git source replacements for fully offline RPM builds.
- Preflight the vendored dependency graph offline while constructing the SRPM.

* Thu Aug 20 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.15-1
- Admit the pinned hypr-slint-runtime release in the supply-chain policy.

* Thu Aug 20 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.14-1
- Replace fixed-rate Slint polling with event-driven, per-output rendering.
- Defer fullscreen buffer acquisition until an output is actually dirty.
- Bound presenter retry backoff and disable idle caret animation.

* Wed Aug 19 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.13-1
- Synchronize the background-worker wake test with the callback it verifies.

* Wed Aug 19 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.12-1
- Reuse shared canonical monitor identity across greeter and lockscreen.
- Stabilize Wayland output identity and detach daemonized lock startup cleanly.
- Preserve non-blocking native cached background presentation on every output.

* Tue Aug 18 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.11-1
- Keep the restart and shutdown controls left-aligned at bounded widths.

* Tue Aug 18 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.10-1
- Reconcile /var/lib/vigil ownership with the greeter account selected by an
  existing greetd config, preserving operator-owned configuration and state.

* Mon Aug 17 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.9-1
- Fedora: own /var/lib/vigil as greetd's "greetd" user (Arch's is "greeter"),
  so remembered user/session state actually persists; setup-greetd probes for
  the distro's greeter account instead of hardcoding one.

* Sun Aug 16 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.8-1
- Embed slint-kit UI so the default theme compiles without the build-host
  cargo git checkout (packaged greeter panic on a fresh install).

* Sun Aug 16 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.7-1
- Snapshot Arch sources on tag builds so the PKGBUILD checksum can match.

* Sun Aug 16 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.6-1
- Commit lock buffers on every configure, including same-size DPMS/VT.
- Defer lock wallpaper decode until after the first painted frame.
- Do not rebuild the lock scene when only scale/configure repeats.

* Fri Aug 14 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.5-1
- Resolve per-user backgrounds through appearance-profiles.
- Cache and render user backgrounds off the UI thread.
- Focus the Hyprstate monitor-profile origin in vigil and vigil-lock.

* Thu Aug 13 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.4-1
- Reload shared monitor profiles while the greeter is running (#31).
- Pin monitor-profiles to aef5f0e (to_toml/CLI release).

* Thu Aug 06 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.2-1
- logind integration (SetLockedHint, Lock/Unlock, sleep invalidates
  grace); user list with Other… fallback; session default policy

* Wed Aug 05 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.1-1
- Remember last user/session (empty username = one-keypress relogin);
  /etc/pam.d/vigil-lock policy-free pass-through hook

* Wed Aug 05 2026 Mason Rhodes <mrhodesdev@gmail.com> - 0.2.0-1
- First packaged release: greeter (M1.5 spec-complete, multi-GPU) +
  vigil-lock (L1 + grace), vigil.toml config, tmpfiles.d state dir
