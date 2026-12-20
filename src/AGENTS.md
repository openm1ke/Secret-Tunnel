# Desktop UI

Read `python3 scripts/dev.py context desktop` (or the specific feature).
`main.tsx` composes panels; `useDesktopState` owns native polling/commands;
`useProfileEditors`/`useDraft` own drafts and selection after save.
IPC types/defaults are in `appModel.ts`. Shared styles use `styles.css` tokens.
`WorkspaceNavigation.tsx` groups the existing `Tab` destinations; the active tab
still belongs to `App`. `OverviewPanel.tsx` and `connectionView.ts` project controller
state and the actual route. `TunnelScene.tsx` and `overview.css` animate only fresh
traffic for the current session. `OverviewSummary.tsx` reads observed component status,
including freshness, and must not infer capture or leak protection from SSH alone.

`ProfileList.tsx` is shared by the two editors. `ApplicationControls.tsx` keeps
immediate application rules separate from the manual save in `SettingsPanel.tsx`.
The active transfer in `DriveUploadQueue.tsx` owns its process-wide progress command.
Keep its owner mounted across tab changes. `ServerTools.tsx` shares server selection
between tools, without changing the configured tunnel profile.

Use `npm run build`, `npm run test:localization` and the relevant browser fixture.
`npm run test:editors` runs the full UI regression set with mocked Tauri IPC.
It does not prove native interception. Keep terminal renderer isolation and CSP.
Do not extract UI state into a second competing owner to avoid reading the hooks.
