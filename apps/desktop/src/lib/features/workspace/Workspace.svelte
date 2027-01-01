<script lang="ts">
  import { onMount, tick } from "svelte";
  import {
    agentStop,
    agentSummary,
    appDefaults,
    appVersion,
    appQuit,
    docFind,
    docImage,
    docRead,
    folderSuggestions,
    lostDismiss,
    lostSessions,
    onCloseView,
    onNewTerminal,
    onOpenSettings,
    onFocusFolder,
    onDaemonRestarted,
    networkGone,
    onNetwork,
    onQuitRequested,
    onToggleReview,
    openUrl,
    preferencesLoad,
    preferencesSave,
    reviewChanges,
    reviewInMain,
    reviewDoc,
    reviewDocs,
    reviewFile,
    reviewEvidence,
    reviewEvidenceImage,
    reviewEvidencePlay,
    reviewImage,
    reviewMark,
    reviewNeighbours,
    reviewSol,
    reviewRepos,
    reviewUnwatch,
    reviewWatch,
    reviewWork,
    serviceRestart,
    serviceVersion,
    sessionCreate,
    sessionForget,
    sessionKill,
    sessionList,
    sessionRestore,
    sessionSeen,
    sessionWrite,
    shellFound,
    gitBashInstall,
    onCloseRequested,
    updateCheck,
    updateDownload,
    updateIdentity,
    updateInstall,
    updateInstallable,
    onUpdateProgress,
    updateOpened,
    updatePrepare,
    worktreeMemoryLoad,
    worktreeMemorySave,
    glassWindow,
    menuLanguage,
  } from "../../platform/tauri";
  import { createPreferences, DEFAULT_PREFERENCES } from "../../platform/preferences";
  import type { Offer, Preferences, UpdateIdentity } from "../../platform/protocol";
  import { t } from "../../i18n/language.svelte";
  import CloseDialog from "../lanes/CloseDialog.svelte";
  import LaneList from "../lanes/LaneList.svelte";
  import LostPane from "../lanes/LostPane.svelte";
  import { laneName, lanePath, reviewablePlaces } from "../lanes/place";
  import QuitDialog from "../quit/QuitDialog.svelte";
  import { createQuitFlow, type QuitDialogState } from "../quit/quit";
  import SettingsDialog, { type SettingsTab } from "../settings/SettingsDialog.svelte";
  import WhatsNewDialog from "../whatsnew/WhatsNewDialog.svelte";
  import { onStart, parseChangelog } from "../whatsnew/notes";
  import changelogEn from "../../../../../../CHANGELOG.md?raw";
  import changelogEs from "../../../../../../CHANGELOG.es.md?raw";
  import { language, setLanguage } from "../../i18n/language.svelte";
  import { hasCode, hasLoose, say, wholeLabel } from "../review/files";
  import { isHeld, returnsToTerminal } from "../review/focus";
  import type { Pane } from "../review/layout";
  import { createElsewhere } from "../review/elsewhere";
  import { createFollowing } from "../review/following";
  import { createOnScreen } from "../review/onscreen";
  import { createNetworkNotice, followNetwork } from "../network/notice";
  import { createReview, realTimers } from "../review/review";
  import WorktreePicker from "../review/WorktreePicker.svelte";
  import ReviewArea from "../review/ReviewArea.svelte";
  import SolCode from "../review/SolCode.svelte";
  import { createSolPath } from "../review/solpath";
  import type { SolRepo } from "../../platform/review";
  import { hasReview, repoColor, system } from "../../platform/theme";
  import GitBashDialog from "../shell/GitBashDialog.svelte";
  import { createGitBash, NO_GIT_BASH_NEWS } from "../shell/gitbash";
  import { laneShow } from "../lanes/shows";
  import DocTree from "../review/DocTree.svelte";
  import { createSpace, type Space } from "../review/space";
  import Terminal from "../terminal/Terminal.svelte";
  import Toasts from "../toasts/Toasts.svelte";
  import { fieldEdit, shortcutName, windowsShortcut, type Shortcut } from "../../platform/shortcuts";
  import RestartDialog from "../service/RestartDialog.svelte";
  import PrepareDialog from "../update/PrepareDialog.svelte";
  import type { Preparation } from "../update/preparing";
  import { createUpdateFlow } from "../update/flow";
  import { progressOnScreen } from "../update/installing";
  import type { Progress } from "../update/progress";
  import PauseDialog from "../update/PauseDialog.svelte";
  import type { Pause } from "../update/pause";
  import ProgressDialog from "../update/ProgressDialog.svelte";
  import { sendReport } from "../update/report";
  import UpdateDialog from "../update/UpdateDialog.svelte";
  import UpdateMark from "../update/UpdateMark.svelte";
  import { mayOpenSettings, mayShowOffer, wanted } from "../update/offer";
  import { createUpdates } from "../update/updates";
  import { afterOpening, sayOpened, undoneMessage } from "../update/opened";
  import { createServiceMismatch } from "../service/mismatch";
  import FolderInput from "./FolderInput.svelte";
  import Stage from "./Stage.svelte";
  import { startAutoRefresh, type Visibility } from "./autorefresh";
  import { inOrder } from "./startSteps";
  import { createToasts, type Toast } from "../toasts/toasts";
  import { mountedSessions } from "./view";
  import { applyGlass } from "../../platform/glass";
  import { createWorkspace } from "./workspace";

  let toastList = $state<Toast[]>([]);
  const toasts = createToasts({
    setTimer: (fn, ms) => setTimeout(fn, ms),
    clearTimer: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
    onChange: (list) => (toastList = list),
  });
  /** The question before restarting the session service is on screen. */
  let restartDialog = $state(false);
  const serviceMismatch = createServiceMismatch({
    version: serviceVersion,
    restart: serviceRestart,
    toast: toasts.push,
    dismiss: toasts.dismiss,
    busy: toasts.busy,
    asking: (open) => (restartDialog = open),
    blocked: () => closeDialog !== null || quitDialog !== null || settingsOpen || news !== null || gitBashShown || offerShown || prepareShown || progressShown,
  });
  function answerRestart(yes: boolean) {
    if (yes) void serviceMismatch.confirm();
    else serviceMismatch.cancel();
    void recoverTerminalFocus();
  }
  /** Whether this system has the review of changes. */
  const reviewHere = hasReview();
  const review = createReview(
    {
      changes: reviewChanges,
      inMain: reviewInMain,
      file: reviewFile,
      mark: reviewMark,
      docs: reviewDocs,
      doc: reviewDoc,
      readLoose: docRead,
      watch: reviewWatch,
      unwatch: reviewUnwatch,
    },
    (next) => {
      reviews = next;
      arrange();
    },
    realTimers,
    (laneId, checkout, byAuthor) => following.accept(laneId, checkout, byAuthor),
  );
  // Raw: a file can have 50,000 lines, and every state is a new object.
  let reviews = $state.raw(review.state());
  let failedLaneId = $state<string | null>(null);
  /** The lane whose checkout is being looked for while it still shows the files of the one it had. */
  let lookingLaneId = $state<string | null>(null);
  const onScreen = createOnScreen(
    reviewRepos,
    review,
    (laneId) => {
      failedLaneId = laneId;
      arrange();
    },
    (laneId) => {
      lookingLaneId = laneId;
      arrange();
    },
    (laneId, repo) => following.rootOf(laneId, repo),
    (laneId, root) => solPath.docRootOf(laneId, root),
  );
  /** The SOL of each lane: what the left column shows of it changes when this does. */
  let solVersion = $state(0);
  const solPath = createSolPath(
    { sol: reviewSol },
    {
      go: (laneId, repo, root) => following.go(laneId, repo, root),
      changed: () => {
        solVersion++;
        onScreen.refresh();
      },
    },
  );
  /** Worktrees: what the picker, the offer and the lane list show changes when this does. */
  let followVersion = $state(0);
  /** By lane: what happened to the checkout it reviewed. */
  let removedNotes = $state.raw<Record<string, string | null>>({});
  const following = createFollowing(
    { repos: reviewRepos, load: worktreeMemoryLoad, save: worktreeMemorySave },
    {
      offer: (laneId, checkout) => review.offer(laneId, checkout),
      seen: (found) => onScreen.seen(found),
      refresh: () => onScreen.refresh(),
      toast: (message) => toasts.push(message),
      removed: (laneId, message) => (removedNotes = { ...removedNotes, [laneId]: message }),
      changed: () => {
        followVersion++;
        lookElsewhere();
      },
    },
  );
  const elsewhere = createElsewhere(
    { neighbours: reviewNeighbours, work: reviewWork },
    { dismissedAt: (laneId, root) => following.dismissedAt(laneId, root), changed: () => followVersion++ },
  );
  function lookElsewhere() {
    const id = current.view.shown;
    const { lane, soleAgent } = id === null ? { lane: null, soleAgent: null } : following.place(id);
    elsewhere.look(lane, soleAgent);
  }
  let space = $state.raw<Space>({ area: null, notice: null });
  const layout = createSpace(
    (next) => (space = next),
    (laneId) => {
      review.left(laneId);
      void recoverFocus();
    },
  );
  function arrange() {
    const id = current.view.shown;
    layout.update(id, id === null ? undefined : reviews.lanes[id], failedLaneId === id, id !== null && lookingLaneId === id);
  }
  const workspace = createWorkspace(
    {
      restore: sessionRestore,
      lost: lostSessions,
      dismiss: lostDismiss,
      list: sessionList,
      create: sessionCreate,
      forget: sessionForget,
      kill: sessionKill,
      seen: sessionSeen,
      agents: agentSummary,
      defaults: appDefaults,
    },
    (next) => {
      const listing = next.lanes !== current?.lanes;
      const isOther = next.view.shown !== current?.view.shown;
      current = next;
      if (isOther) lookElsewhere();
      // What the review knows of each lane starts here: fed nothing, it shows nothing.
      if (reviewHere) onScreen.update(reviewablePlaces(next.lanes.lanes), next.view.shown);
      arrange();
      if (!listing || !reviewHere) return;
      following.update({
        lanes: next.lanes.lanes.map((lane) => ({
          id: lane.id,
          folder: lane.liveCwd ?? lane.cwd,
          running: lane.status === "running",
          foreground: lane.foreground,
        })),
        listed: next.lanes.listed,
      });
    },
    toasts.push,
  );
  let current = $state(workspace.state());
  let folder = $state("");
  let shell = $state("");
  let home = $state("");
  let canInstall = $state(false);
  let folderInput: FolderInput;

  const pageVisibility: Visibility = {
    isVisible: () => document.visibilityState === "visible",
    onChange: (handler) => {
      document.addEventListener("visibilitychange", handler);
      return () => document.removeEventListener("visibilitychange", handler);
    },
  };

  const lanes = $derived(current.lanes.lanes);

  // A running lane whose × needs a confirmation first.
  let closeDialog = $state<{ id: string; agent: string | null } | null>(null);
  async function closeLane(id: string) {
    const outcome = await workspace.close(id);
    if (outcome.kind === "confirm") closeDialog = { id, agent: outcome.agent };
  }
  // Reads the id before clearing the dialog: the dialog's markup derives from `closeDialog`.
  function confirmCloseDialog() {
    const id = closeDialog?.id;
    closeDialog = null;
    if (id !== undefined) void workspace.confirmClose(id);
  }

  const preferences = createPreferences({ load: preferencesLoad, save: preferencesSave });
  let prefs = $state<Preferences>(DEFAULT_PREFERENCES);
  $effect(() => {
    const opacity = prefs.windowOpacity;
    applyGlass(opacity, document.documentElement, glassWindow).catch((cause) => console.error("window glass failed", cause));
  });
  /** Applies at once and saves; a save that fails is said once and the choice stays for this session. */
  function changePreferences(patch: Partial<Preferences>) {
    prefs = { ...prefs, ...patch };
    if (patch.language) setLanguage(patch.language);
    if (patch.checkUpdates === false) updates.stopRetries();
    // One already found goes with the choice.
    if (patch.prereleases === false) offer = wanted(offer, false);
    const saved = preferences.choose(patch);
    // The check reads the choice from the file.
    if (patch.prereleases) saved.then(updates.auto, () => {});
    saved.catch((cause) => toasts.push(t("workspace.error.saveSettings", { error: cause instanceof Error ? cause.message : String(cause) })));
  }
  /** Counts the documents picked in the tree of the left column. */
  let docsPicked = $state(0);
  function pickFromColumn(path: string) {
    docsPicked++;
    openDocument(path);
  }
  /** Opens a document of the lane on screen; one of a SOL takes the review to its code. */
  function openDocument(path: string) {
    void review.openDoc(path);
    const lane = shown === null ? null : following.place(shown).lane;
    const codeRoot = space.area?.root;
    if (lane && codeRoot) void solPath.opened(lane.id, lane.home.current.root, codeRoot, path);
  }
  /** Opens the document at `at`, of any folder, above the terminal of `laneId`. One still being looked for may not be
   * there: then nothing happens. */
  async function openByPath(laneId: string, at: string | Promise<string | null>) {
    if (!reviewHere) return;
    try {
      if (!(await review.openLoose(laneId, at))) return;
    } catch (cause) {
      console.error("review_find_docs failed", cause);
      return;
    }
    // The review may have been hidden: then nobody knew what is on screen.
    onScreen.refresh();
    panes = { ...panes, [laneId]: "docs" };
    if (laneId === shown) docsPicked++;
  }
  const followLink = (laneId: string, path: string) => openByPath(laneId, docFind("/", [path]).then(([found]) => found));
  function goToCode(code: SolRepo) {
    if (shown === null) return;
    following.go(shown, code.repo, code.checkout.root);
    void recoverTerminalFocus();
  }
  /** What changed since the version last seen, shown once; the version is saved as seen when it is closed. */
  let news = $state.raw<{ version: string; seen: string | null } | null>(null);
  const changelogOf = { en: changelogEn, es: changelogEs };
  /** In the language on screen: a change of language while it is open shows the other text. */
  const newsNotes = $derived(news ? onStart(parseChangelog(changelogOf[language()]), news.seen, news.version).show : []);
  async function showNews(seen: string | null) {
    try {
      const version = await appVersion();
      const { show, record } = onStart(parseChangelog(changelogEn), seen, version);
      if (show.length > 0) news = { version, seen };
      else if (record !== null) changePreferences({ seenVersion: record });
    } catch (cause) {
      console.error("what's new failed", cause);
    }
  }
  function closeNews() {
    if (news) changePreferences({ seenVersion: news.version });
    news = null;
    void recoverTerminalFocus();
  }
  // The native menu speaks the language on screen too.
  $effect(() => {
    menuLanguage(language()).catch((cause) => console.error("the menu's language failed", cause));
  });
  let settingsOpen = $state(false);
  let settingsTab = $state<SettingsTab>("appearance");
  function openSettings(tab: SettingsTab = "appearance") {
    if (settingsOpen || !mayOpenSettings({ quit: quitDialog !== null, close: closeDialog !== null, restart: restartDialog })) return;
    settingsTab = tab;
    settingsOpen = true;
    // It may have been installed by hand since it was last asked.
    if (system() === "windows") void gitBashFlow.look();
  }
  function closeSettings() {
    settingsOpen = false;
    void recoverTerminalFocus();
  }
  /** What quitting now would touch of an install of Git. */
  const gitAtWork = $derived.by(() => {
    const at = gitBash.step?.state;
    if (at === "installing") return "installing";
    return at === "looking" || at === "downloading" ? "downloading" : null;
  });
  let quitDialog = $state<QuitDialogState | null>(null);
  /** The newer version found: pending until the app closes. */
  let offer = $state.raw<Offer | null>(null);
  /** Its dialog is wanted on screen; it waits until no other is there. */
  let offerOpen = $state(false);
  /** The person asked for it, in Settings. By itself it does not open over an update under way. */
  let offerAsked = $state(false);
  /** What would be under or over a dialog about an update. */
  const inTheWay = $derived({ news: news !== null, settings: settingsOpen, quit: quitDialog !== null, close: closeDialog !== null, restart: restartDialog });
  /** Git Bash missing on Windows, and its install. */
  let gitBash = $state.raw(NO_GIT_BASH_NEWS);
  const gitBashFlow = createGitBash({ found: shellFound, install: gitBashInstall, choose: changePreferences, changed: (next) => (gitBash = next) });
  /** Its question is on screen; like the dialog of an update, it waits for the others. */
  const gitBashShown = $derived(gitBash.asking && mayShowOffer(inTheWay));
  function installFromSettings() {
    settingsOpen = false;
    gitBashFlow.ask();
  }
  function answerGitBash(answer: () => void) {
    answer();
    void recoverTerminalFocus();
  }
  /** What will sign the new version, for what its dialog says; null while it is not known. */
  let identity = $state.raw<UpdateIdentity | null>(null);
  let preparation = $state.raw<Preparation | null>(null);
  const prepareShown = $derived(preparation !== null && preparation.shown && preparation.step.at !== "waiting" && preparation.step.at !== "ready" && (preparation.step.at === "saving" || mayShowOffer(inTheWay)));
  /** The update under way, from "Update" on. */
  let progress = $state.raw<Progress | null>(null);
  const progressShown = $derived(progressOnScreen(progress, preparation) && (progress?.failure === null || mayShowOffer(inTheWay)));
  /** From "Update" until its pause is on screen, and from the end of the pause on. */
  let updateUnderWay = $state(false);
  /** The new version is ready, and Kyra is about to restart. */
  let pause = $state.raw<Pause | null>(null);
  /** The version that waits for a restart. */
  let readyVersion = $state<string | null>(null);
  const pauseShown = $derived(pause !== null && mayShowOffer(inTheWay));
  /** An update asks or tells something in a dialog; its cards, with how it goes, leave Kyra free. */
  const updateDialog = $derived((prepareShown && preparation?.step.at === "choose") || (progressShown && progress?.failure !== null) || pauseShown);
  const offerShown = $derived(offerOpen && offer !== null && (offerAsked || !updateUnderWay) && !updateDialog && !gitBashShown && mayShowOffer(inTheWay));
  // Those dialogs and cards also go by themselves, and take the focus with them.
  let drawn = "";
  $effect(() => {
    const now = [prepareShown, progressShown, pauseShown, updateDialog].join();
    if (drawn !== "" && drawn !== now) void recoverTerminalFocus();
    drawn = now;
  });
  const { preparing, installing, pause: restartPause } = createUpdateFlow({
    sessions: sessionList,
    laneName: (session) => titleOf(session.id),
    input: sessionWrite,
    request: () => prefs.saveRequest ?? "",
    now: Date.now,
    timers: realTimers,
    notify: toasts.push,
    download: updateDownload,
    prepare: updatePrepare,
    install: updateInstall,
    ready: (version) => (readyVersion = version),
    visible: () => pauseShown && pageVisibility.isVisible(),
    showPause: (next) => (pause = next),
    toast: toasts.push,
    dismiss: toasts.dismiss,
    showPreparation: (next) => (preparation = next),
    showProgress: (next) => (progress = next),
    underWay: (yes) => (updateUnderWay = yes),
  });
  function startUpdate(found: Offer) {
    updates.close(found);
    void installing.update(found.version);
  }
  /** The saving goes on out of sight; the notice of the update brings it back. */
  function hideSaving() {
    preparing.hide();
    installing.hide();
    void recoverTerminalFocus();
  }
  /** After a press that takes the preparation's dialog away. */
  function putAway(job: void | Promise<void>) {
    void Promise.resolve(job).then(recoverTerminalFocus);
  }
  const updates = createUpdates({
    check: async (force) => wanted(await updateCheck(force), prefs.prereleases),
    enabled: () => prefs.checkUpdates,
    now: () => Date.now(),
    announced: () => prefs.announcedVersion,
    save: changePreferences,
    pend: (found) => {
      offer = found;
      if (found.canInstall) {
        updateIdentity().then(
          (next) => (identity = next),
          (cause) => console.error("update_identity failed", cause),
        );
      }
    },
    open: (open) => {
      offerOpen = open;
      if (!open) offerAsked = false;
    },
    timers: realTimers,
  });
  /** "See what changed" in Settings: Settings closes to make room for the dialog. */
  function seeUpdate() {
    offerAsked = true;
    if (offer) updates.see(offer);
    closeSettings();
  }
  function closeUpdate(found: Offer) {
    updates.close(found);
    void recoverTerminalFocus();
  }
  /** The dialog goes once the page is open; the version stays pending. */
  async function downloadUpdate(found: Offer) {
    if (found.download === null) return;
    await openUrl(found.download);
    // It may have been closed while the browser was opening.
    if (offerOpen) closeUpdate(found);
  }
  const quit = createQuitFlow({
    agents: agentSummary,
    stop: agentStop,
    exit: appQuit,
    preferences,
    show: (dialog) => (quitDialog = dialog),
    notify: toasts.push,
    installingGit: () => gitAtWork !== null,
  });
  function askToQuit() {
    settingsOpen = false;
    // Both dialogs would take the same Enter.
    serviceMismatch.cancel();
    void quit.requested();
  }
  // Only while there is something to lose, which is only on Windows: listening holds the window's close back.
  const holdsClose = $derived(gitAtWork !== null);
  $effect(() => {
    if (!holdsClose) return;
    const stop = onCloseRequested(askToQuit).catch((cause) => {
      console.error("close requests are not listened to", cause);
      toasts.push(t("workspace.error.closeWindow", { error: cause instanceof Error ? cause.message : String(cause) }));
      return () => {};
    });
    return () => void stop.then((unlisten) => unlisten());
  });
  const titleOf = (sessionId: string) => {
    const lane = lanes.find((l) => l.id === sessionId);
    return lane ? laneName(lane, home) : t("workspace.terminalFallback");
  };
  const shown = $derived(current.view.shown);
  /** How often the document opened by its path is looked at: nothing tells when a file outside the checkout changes. */
  const LOOSE_REFRESH_MS = 2_000;
  const looseLane = $derived(shown !== null && space.area?.loose ? shown : null);
  $effect(() => {
    const laneId = looseLane;
    if (laneId === null) return;
    return startAutoRefresh(() => review.refreshLoose(laneId), pageVisibility, {
      every: (fn, ms) => setInterval(fn, ms),
      stop: (handle) => clearInterval(handle as ReturnType<typeof setInterval>),
    }, LOOSE_REFRESH_MS);
  });
  const sol = $derived.by(() => {
    void solVersion;
    return shown === null ? null : solPath.of(shown);
  });
  $effect(() => {
    const lane = shown === null ? null : following.place(shown).lane;
    const codeRoot = space.area?.root;
    if (lane && codeRoot) void solPath.look(lane.id, lane.home.current.root, codeRoot);
  });
  /** Which repo of the SOL the code on screen is in, when there is more than one to tell apart. */
  const codeRepo = $derived.by(() => {
    const index = sol?.code.findIndex((code) => code.checkout.root === space.area?.root) ?? -1;
    if (!sol || index < 0 || sol.code.length < 2) return null;
    return { name: sol.code[index].repo.mainRoot.split("/").filter(Boolean).at(-1) ?? "", color: repoColor(index) };
  });
  const columnDocs = $derived(prefs.docTree === "sidebar" && shown !== null && space.area !== null && space.area.docs.length > 0 ? space.area : null);
  const picker = $derived.by(() => {
    void followVersion;
    return shown === null ? null : following.picker(shown);
  });
  const reviewing = $derived.by(() => {
    void followVersion;
    return following.reviewing();
  });
  /** What each lane shows besides its terminal, for its icons in the list. */
  const shows = $derived.by(() => {
    void followVersion;
    void solVersion;
    return Object.fromEntries(lanes.map((lane) => [lane.id, laneShow(reviews.lanes[lane.id], following.reviewedRepo(lane.id), solPath.of(lane.id))]));
  });
  const offered = $derived(shown === null ? null : (reviews.lanes[shown]?.offered ?? null));
  const notice = $derived.by(() => {
    void followVersion;
    const lane = shown === null ? null : following.place(shown).lane;
    const told = lane && elsewhere.notice(lane.id, lane.home.mainRoot);
    // A repo with code of the lane's SOL has its card already.
    return told && !sol?.code.some((code) => code.repo.mainRoot === told.repo.mainRoot) ? told : null;
  });
  const note = $derived(shown === null ? null : (removedNotes[shown] ?? null));
  const whole = $derived.by(() => {
    const lane = shown === null ? undefined : reviews.lanes[shown];
    return lane?.open && lane.changes ? wholeLabel(lane.changes.base, lane.whole) : null;
  });
  function switchWhole() {
    review.toggleWhole();
    layout.announce();
  }

  // One is enough: `mountedSessions` gives the lane on screen or nothing.
  let terminal = $state<Terminal>();
  /** "One at a time": the pane each lane shows; a lane the user did not touch shows its terminal. */
  let panes = $state<Record<string, Pane>>({});
  async function pickPane(pane: Pane) {
    if (shown === null) return;
    panes = { ...panes, [shown]: pane };
    if (pane !== "terminal") return;
    await tick();
    terminal?.focus();
  }
  function toggleReview() {
    if (onScreen.toggle(space.area !== null)) layout.announce();
    void recoverFocus();
  }
  /** The offer or the picker went and took the focus with it. */
  async function recoverTerminalFocus() {
    await tick();
    const dialog = closeDialog !== null || quitDialog !== null || restartDialog || settingsOpen || gitBashShown || offerShown || updateDialog;
    if (returnsToTerminal({ open: false, held: isHeld(document), dialog })) terminal?.focus();
  }
  /** A click on the lane on screen brings its review back to what its terminal has; on another, it shows that one. */
  function selectLane(id: string) {
    if (id !== shown) return workspace.select(id);
    solPath.leave(id);
    following.followTerminal(id);
    void recoverTerminalFocus();
  }
  function pickCheckout(root: string | null) {
    if (shown === null) return;
    if (root === null) solPath.leave(shown);
    following.pick(shown, root);
    void recoverTerminalFocus();
  }
  function answerElsewhere(review: boolean) {
    if (shown === null || !notice) return;
    const answered = notice;
    following.answer(shown, answered, review);
    elsewhere.clear(shown);
    void recoverTerminalFocus();
  }
  function acceptOffer() {
    review.acceptOffer();
    void recoverTerminalFocus();
  }
  /** The terminal keeps the focus; if nothing has it when the review is gone, it goes back there. */
  async function recoverFocus() {
    await tick();
    const dialog = closeDialog !== null || quitDialog !== null || restartDialog || settingsOpen || gitBashShown || offerShown || updateDialog;
    if (returnsToTerminal({ open: space.area !== null, held: isHeld(document), dialog })) terminal?.focus();
  }

  // What the menu asks for, which on Windows the page asks too.
  function closeShown(id: string) {
    // Not behind the dialog the user is in.
    if (!settingsOpen && !restartDialog && !gitBashShown && !offerShown && !updateDialog) void closeLane(id);
  }
  function newTerminal() {
    if (shell) void workspace.newTerminalHere(shell, folder);
  }
  const goToFolder = () => folderInput.focusField();
  const SHORTCUTS: Record<Shortcut, () => void> = {
    newTerminal,
    settings: () => openSettings(),
    quit: askToQuit,
    close: () => {
      if (current.view.shown !== null) closeShown(current.view.shown);
    },
    folder: goToFolder,
  };
  const inTerminal = (at: EventTarget | null) => at instanceof Element && at.closest(".xterm") !== null;
  const TEXT_INPUTS = ["text", "search", "url", "tel", "email", "password", "number"];
  /** A text field, which the terminal's input is not. */
  const isField = (at: EventTarget | null) =>
    !inTerminal(at) && (at instanceof HTMLTextAreaElement || (at instanceof HTMLInputElement && TEXT_INPUTS.includes(at.type)));
  /** The webview's menu of the right click offers to reload and to print: it opens only for its Copy and Paste. */
  function onContextMenu(event: MouseEvent) {
    if (system() === "macos" || inTerminal(event.target) || isField(event.target)) return;
    // On selected text WebKitGTK's menu is its Copy alone.
    if (system() === "linux" && onSelection(event)) return;
    event.preventDefault();
  }
  /** Selected text scrolled out of view keeps its rectangles, over whatever is drawn there: the text under the point has
   * to be selected too. */
  function onSelection({ clientX: x, clientY: y }: MouseEvent) {
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed) return false;
    const range = selection.getRangeAt(0);
    if (!Array.from(range.getClientRects()).some((r) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom)) return false;
    // A webview that cannot tell what is at a point is left with the rectangles.
    if (!document.caretRangeFromPoint) return true;
    const at = document.caretRangeFromPoint(x, y);
    return at !== null && range.isPointInRange(at.startContainer, at.startOffset);
  }
  function onShortcut(event: KeyboardEvent) {
    const edit = fieldEdit(event);
    if (edit && isField(event.target)) {
      event.preventDefault();
      document.execCommand(edit);
      return;
    }
    const shortcut = windowsShortcut(event);
    if (!shortcut) return;
    // Neither the terminal nor the webview has it too.
    event.preventDefault();
    event.stopPropagation();
    // Held, it acts once: Ctrl+Shift+W would close one terminal after another.
    if (!event.repeat) SHORTCUTS[shortcut]();
  }

  onMount(() => {
    workspace.defaults().then((defaults) => {
      if (!defaults) return;
      shell = defaults.shell;
      folder = defaults.home;
      home = defaults.home;
    });
    // Asked for by itself: Settings must know it even where the shell or home cannot be read.
    updateInstallable().then(
      (can) => (canInstall = can),
      (cause) => console.error("update_installable failed", cause),
    );
    let seen: { version: string | null } | null = null;
    const started = inOrder([
      () =>
        preferences.get().then(
          (loaded) => {
            prefs = loaded;
            setLanguage(loaded.language);
            seen = { version: loaded.seenVersion };
          },
          (cause) => toasts.push(t("workspace.error.readSettings", { error: cause instanceof Error ? cause.message : String(cause) })),
        ),
      // Before the steps below, so that the first check for a new version comes after "What's new" is up.
      () => seen && showNews(seen.version),
      // What was chosen says whether to tell that Git Bash is missing; unread, nothing is told.
      () => (seen && system() === "windows" ? gitBashFlow.start(prefs) : undefined),
    ]);
    /** Whether this opening is being told, and the service restarted in the meantime. */
    let opening = false;
    let restartedMeanwhile = false;
    void following.start();
    const restored = workspace.restore();
    // Once the language is known and the lanes are up. A new version restarts the session service here, when it
    // says to; the version put back is not offered by itself again.
    void afterOpening(
      [started, restored],
      () =>
        sayOpened({
          list: sessionList,
          drawn: tick,
          opened: async () => {
            opening = true;
            try {
              const { undone, reopened } = await updateOpened();
              workspace.reopened(reopened);
              return undone;
            } finally {
              opening = false;
              if (restartedMeanwhile) serviceRestarted();
            }
          },
          undone: (undone) => {
            changePreferences({ announcedVersion: undone.version });
            toasts.push(undoneMessage(undone), { sticky: true });
          },
          timers: realTimers,
        }),
      // Once the language is known, so the notice speaks it, and after a restart of the service there may be.
      [() => serviceMismatch.check(), () => updates.auto()],
    );
    const network = createNetworkNotice({ push: toasts.push, dismiss: toasts.dismiss, timers: realTimers });
    const networkAway = () => network.gone();
    const networkBack = () => {
      network.back();
      void updates.networkBack();
    };
    // The window tells it on Linux, and the system on macOS.
    window.addEventListener("offline", networkAway);
    window.addEventListener("online", networkBack);
    const unfollowNetwork = followNetwork({ listen: onNetwork, gone: networkGone }, (up) => (up ? networkBack() : networkAway()));
    const refresh = () => {
      workspace.attend(true);
      void updates.cameToFront();
      return workspace.refresh();
    };
    const away = () => workspace.attend(false);
    workspace.attend(document.hasFocus());
    window.addEventListener("focus", refresh);
    window.addEventListener("blur", away);
    // The steps before an update look at the lanes on the same clock.
    const poll = () => {
      void preparing.refresh();
      return workspace.poll();
    };
    const stopAutoRefresh = startAutoRefresh(poll, pageVisibility, {
      every: (fn, ms) => setInterval(fn, ms),
      stop: (handle) => clearInterval(handle as ReturnType<typeof setInterval>),
    });
    // Without it the dialog of an update only misses how far the download is.
    const stopProgressListening = onUpdateProgress(installing.report).catch((cause) => {
      console.error("cannot listen for the progress of an update", cause);
      return () => {};
    });
    const followVisibility = () => {
      onScreen.visible(pageVisibility.isVisible());
      following.visible(pageVisibility.isVisible());
    };
    followVisibility();
    const stopFollowingVisibility = pageVisibility.onChange(followVisibility);
    const stopListening = workspace.listenForClose(onCloseView, closeShown);
    const stopQuitListening = onQuitRequested(askToQuit).catch((cause) => {
      toasts.push(t("workspace.error.cmdQ", { key: shortcutName("Q"), error: cause instanceof Error ? cause.message : String(cause) }));
      return () => {};
    });
    const stopNewTerminalListening = onNewTerminal(newTerminal).catch((cause) => {
      toasts.push(t("workspace.error.cmdT", { key: shortcutName("T"), error: cause instanceof Error ? cause.message : String(cause) }));
      return () => {};
    });
    const stopFocusFolderListening = onFocusFolder(goToFolder).catch((cause) => {
      toasts.push(t("workspace.error.cmdL", { key: shortcutName("L"), error: cause instanceof Error ? cause.message : String(cause) }));
      return () => {};
    });
    const stopReviewListening = onToggleReview(toggleReview).catch((cause) => {
      toasts.push(t("workspace.error.cmdD", { key: shortcutName("D"), error: cause instanceof Error ? cause.message : String(cause) }));
      return () => {};
    });
    const stopSettingsListening = onOpenSettings(() => openSettings()).catch((cause) => {
      toasts.push(t("workspace.error.cmdComma", { key: shortcutName(","), error: cause instanceof Error ? cause.message : String(cause) }));
      return () => {};
    });
    const stopRestartListening = onDaemonRestarted(() => {
      // The restart of an update: its lanes are being opened again, and are not lost.
      if (opening) restartedMeanwhile = true;
      else serviceRestarted();
    }).catch((cause) => {
      toasts.push(t("workspace.error.restart", { error: cause instanceof Error ? cause.message : String(cause) }));
      return () => {};
    });
    function serviceRestarted() {
      restartedMeanwhile = false;
      void workspace.daemonRestarted();
      const asked = restartDialog;
      // The question can go with the notice, and take the focus with it.
      void serviceMismatch.recheck().then(() => {
        if (asked && !restartDialog) void recoverTerminalFocus();
      });
    }
    return () => {
      network.stop();
      window.removeEventListener("offline", networkAway);
      window.removeEventListener("online", networkBack);
      window.removeEventListener("focus", refresh);
      window.removeEventListener("blur", away);
      unfollowNetwork();
      stopRestartListening.then((stop) => stop());
      stopNewTerminalListening.then((stop) => stop());
      stopFocusFolderListening.then((stop) => stop());
      stopReviewListening.then((stop) => stop());
      stopSettingsListening.then((stop) => stop());
      stopProgressListening.then((stop) => stop());
      stopFollowingVisibility();
      onScreen.visible(false);
      following.visible(false);
      stopAutoRefresh();
      updates.stopRetries();
      stopListening.then((stop) => stop());
      stopQuitListening.then((stop) => stop());
    };
  });
</script>

<svelte:window onkeydowncapture={onShortcut} oncontextmenu={onContextMenu} />

<div class="workspace">
  <aside>
    <form
      onsubmit={(event) => {
        event.preventDefault();
        workspace.newTerminal(shell, folder);
      }}
    >
      <FolderInput bind:this={folderInput} bind:value={folder} fetch={folderSuggestions} label={t("workspace.folder.label")} {home} />
      <button type="submit" disabled={!shell || !folder}>{t("workspace.newTerminal")}</button>
    </form>
    <h2 class="heading">{t("workspace.terminals")}</h2>
    <LaneList {lanes} {home} shownId={shown} {reviewing} {shows} showsAs={prefs.laneShows} onSelect={selectLane} onClose={closeLane} />
    <UpdateMark
      version={readyVersion ?? offer?.version ?? null}
      ready={readyVersion !== null}
      onOpen={() => (readyVersion === null ? openSettings("updates") : void installing.update(readyVersion))}
    />
    <WorktreePicker
      {picker}
      {offered}
      {note}
      onPick={pickCheckout}
      onAccept={acceptOffer}
      elsewhere={notice}
      onElsewhere={answerElsewhere}
      {whole}
      onWhole={switchWhole}
    />
    {#if sol}<SolCode {sol} reviewing={space.area?.root ?? null} onPick={goToCode} />{/if}
    {#if columnDocs}
      <section class="column-docs" aria-label={t("workspace.documents.label")}>
        <h2>{t("workspace.documents")}</h2>
        <DocTree
          docs={columnDocs.docs}
          openPath={hasLoose(columnDocs) ? null : (columnDocs.doc?.entry.path ?? null)}
          unseen={new Set(columnDocs.unseenDocs)}
          onPick={pickFromColumn}
        />
      </section>
    {/if}
  </aside>

  <section>
    <Stage
      layout={prefs.reviewLayout}
      sizes={{ docsShare: prefs.docsShare, terminalStripPx: prefs.terminalStripPx }}
      reviewing={shown !== null && space.area !== null}
      hasCode={space.area !== null && hasCode(space.area)}
      chosen={shown === null ? undefined : panes[shown]}
      onPane={pickPane}
      onSizes={changePreferences}
    >
      {#snippet reviewArea(view)}
        {#if shown !== null && space.area}
          {#key shown}
            <ReviewArea
              review={space.area}
              failed={failedLaneId === shown}
              repo={picker && picker.home !== null ? picker.repoName : null}
              onOpen={(path) => void review.openFile(path)}
              onScrolled={(path, top) => onScreen.scrolled(shown, path, top)}
              onFocusLost={() => terminal?.focus()}
              onMark={() => review.mark()}
              onOpenDoc={openDocument}
              onDocScrolled={(path, top, place) => onScreen.docScrolled(shown, path, top, place)}
              onWeb={(url) => void openUrl(url).catch((cause) => console.error("open_url failed", cause))}
              loadImage={(source, docPath, href) => reviewImage(space.area!.docRoot ?? space.area!.root!, source, docPath, href)}
              evidence={{ list: reviewEvidence, image: reviewEvidenceImage, play: reviewEvidencePlay }}
              stacked={view.stacked}
              pane={view.pane}
              docsShare={view.docsShare}
              onDocsShare={view.onDocsShare}
              onDocsShareEnd={view.onDocsShareEnd}
              tree={prefs.docTree}
              {codeRepo}
              picked={docsPicked}
              byPath={{
                repo: following.reviewedRepo(shown),
                onLink: (path) => void followLink(shown, path),
                onScrolled: (path, top, place) => review.looseScrolled(shown, path, top, place),
                loadImage: docImage,
              }}
            />
          {/key}
        {/if}
      {/snippet}
      {#snippet terminals()}
        {#each mountedSessions(current.view) as sessionId (sessionId)}
          {@const lane = lanes.find((l) => l.id === sessionId)}
          {#if lane?.status === "lost"}
            <LostPane folder={lanePath(lane, home)} />
          {:else}
            <!-- Transparency is fixed when a terminal is made: crossing 100% makes it again. -->
            {#key prefs.windowOpacity < 100}
              <Terminal
                bind:this={terminal}
                {sessionId}
                exited={lane?.status !== "running"}
                onExited={(code) => workspace.exited(sessionId, code)}
                folder={lane?.liveCwd ?? lane?.cwd ?? home}
                onOpenDoc={(at) => void openByPath(sessionId, at)}
                opacity={prefs.windowOpacity}
              />
            {/key}
          {/if}
        {:else}
          <p class="empty">{t("workspace.empty")}</p>
        {/each}
      {/snippet}
    </Stage>
    <!-- Always there: a screen reader only tells what changes in it. -->
    <div class="notice" role="status">{#if space.notice}<p>{say(space.notice)}</p>{/if}</div>
  </section>
</div>

{#if closeDialog}
  {@const pending = closeDialog}
  <CloseDialog
    title={titleOf(pending.id)}
    agent={pending.agent}
    onConfirm={confirmCloseDialog}
    onCancel={() => (closeDialog = null)}
  />
{/if}

{#if quitDialog}
  <QuitDialog
    agents={quitDialog.agents}
    stopAtFirst={quitDialog.stopAgents}
    git={gitAtWork}
    {titleOf}
    onConfirm={(choice) => void quit.confirm(choice)}
    onCancel={quit.cancel}
  />
{/if}

{#if restartDialog}
  <RestartDialog onConfirm={() => answerRestart(true)} onCancel={() => answerRestart(false)} />
{/if}

{#if news && !settingsOpen && quitDialog === null && closeDialog === null && !restartDialog}
  <WhatsNewDialog version={news.version} notes={newsNotes} onClose={closeNews} />
{/if}

{#if gitBash.step !== null || gitBashShown}
  <GitBashDialog
    step={gitBash.step}
    onInstall={() => answerGitBash(gitBashFlow.install)}
    onUsePowerShell={() => answerGitBash(gitBashFlow.usePowerShell)}
    onClose={() => answerGitBash(gitBashFlow.close)}
  />
{/if}

{#if offer && offerShown}
  {@const found = offer}
  <UpdateDialog offer={found} lang={language()} {identity} onClose={() => closeUpdate(found)} onUpdate={() => startUpdate(found)} onDownload={() => downloadUpdate(found)} />
{/if}

{#if preparation && prepareShown}
  <PrepareDialog
    view={preparation}
    onWait={() => putAway(preparing.wait())}
    onStop={() => void preparing.stop()}
    onAskToo={(ids) => putAway(preparing.askToo(ids))}
    onGoOn={() => putAway(preparing.goOn())}
    onHide={hideSaving}
  />
{/if}

{#if progress && progressShown}
  <ProgressDialog
    view={progress}
    onHide={() => putAway(installing.hide())}
    onClose={() => putAway(installing.close())}
    onReport={() => sendReport(progress, { installed: appVersion, home, open: openUrl })}
  />
{/if}

{#if pause && pauseShown}
  <PauseDialog view={pause} onNow={() => putAway(restartPause.now())} onLater={() => putAway(restartPause.later())} />
{/if}

{#if settingsOpen}
  <SettingsDialog
    preferences={prefs}
    onChange={changePreferences}
    onClose={closeSettings}
    pending={offer?.version ?? null}
    onCheck={updates.ask}
    onSee={seeUpdate}
    installs={canInstall}
    start={settingsTab}
    gitBashMissing={gitBash.missing}
    onInstallGitBash={installFromSettings}
  />
{/if}

<Toasts toasts={toastList} onDismiss={toasts.dismiss} onHover={toasts.hover} />

<style>
  .workspace {
    display: grid;
    grid-template-columns: 260px 1fr;
    height: 100vh;
    background: var(--k-surface);
    color: var(--k-text);
    font: 13px system-ui, sans-serif;
  }
  aside {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow-y: auto;
    border-right: 1px solid var(--k-border);
  }
  aside form {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px;
  }
  aside form :global(input) {
    padding: 6px 8px;
    border: 1px solid var(--k-border);
    border-radius: 6px;
    background: var(--k-canvas);
    color: var(--k-text);
  }
  aside form :global(input:focus) {
    outline: none;
    border-color: var(--k-accent);
  }
  aside form button {
    padding: 6px;
    border: 0;
    border-radius: 6px;
    background: var(--k-accent-strong);
    color: var(--k-text);
    cursor: pointer;
  }
  aside form button:hover:not(:disabled) {
    background: var(--k-accent);
  }
  aside form button:disabled {
    opacity: 0.45;
    cursor: default;
  }
  section {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  section > :global(*) {
    flex: 1;
    min-height: 0;
  }
  /* Over the terminal, and over the layers xterm has. */
  .notice {
    position: absolute;
    top: 8px;
    right: 20px;
    z-index: 12;
    pointer-events: none;
  }
  .notice p {
    margin: 0;
    padding: 6px 10px;
    border: 1px solid var(--k-border);
    border-radius: 6px;
    background: var(--k-raised);
  }
  .empty {
    padding: 16px;
    opacity: 0.6;
  }
  .heading {
    margin: 0;
    padding: 8px 10px 2px;
    color: var(--k-muted);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }
  .column-docs {
    flex: none;
    border-top: 1px solid var(--k-border);
  }
  .column-docs h2 {
    margin: 0;
    padding: 8px 10px 2px;
    color: var(--k-muted);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }
</style>
