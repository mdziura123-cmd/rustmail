import { invoke } from "@tauri-apps/api/core";
import { cleanDisplay, stripEmoji } from "./util";
import { protectEmoji } from "./emoji";
const keepEmoji = (s: string | null | undefined) => stripEmoji(protectEmoji(s ?? ""));
import type { Place, WeatherData } from "./weather";
import type {
  AppInfo, BgMode, CacheStatus, CalEvent, FlushResult, GmailNotice, ImapAccount, ImapActOut, ImapFolder, ImapMsg, ImapPage, ImapRow, SharedIn, TalkItem,
  ImapStart, MailPreset, MailServers, MailSource, NotifyStatus, OutboxItem, OutgoingMessage, PgpImport, PgpKey, PgpOpened,
  PgpRecipients, PgpStatus, SavedFile, SchedItem, SenderLists, SpamConfig, SpamLogEntry, SpamScanOutcome, SpamStatus, TrainItem,
  UpdateInfo, UpdateState,
} from "./types";

/** Serwer pocztowy mógł wysłać cokolwiek: znaki sterujące i nadmiar tekstu są usuwane przed pokazaniem. */
const cleanFolder = (f: ImapFolder): ImapFolder => ({ ...f, label: cleanDisplay(f.label, 80) });
const cleanRow = (r: ImapRow): ImapRow => ({ ...r, from: cleanDisplay(r.from, 120), subject: cleanDisplay(r.subject, 200) });
const cleanPage = (p: ImapPage): ImapPage => ({ ...p, rows: p.rows.map(cleanRow) });

const cleanMsg = (m: ImapMsg): ImapMsg => ({
  ...m, from: cleanDisplay(m.from, 200), to: cleanDisplay(m.to, 500), cc: cleanDisplay(m.cc, 500),
  subject: cleanDisplay(m.subject, 300), text: keepEmoji(m.text), html: keepEmoji(m.html),
  attachments: m.attachments.map((x) => ({ ...x, name: cleanDisplay(x.name, 150) })),
});

/** Zmiana w kalendarzu – telefon odświeża wtedy alarmy przypomnień. */
const calChanged = <T,>(v: T): T => { window.dispatchEvent(new Event("rm-cal")); return v; };

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  imapOutboxQueue: (account: string, msg: OutgoingMessage) => invoke<number>("imap_outbox_queue", { account, msg }),
  imapOutboxList: (account: string) => invoke<OutboxItem[]>("imap_outbox_list", { account }),
  imapOutboxRetry: (account: string, id: number) => invoke<void>("imap_outbox_retry", { account, id }),
  imapOutboxDelete: (account: string, id: number) => invoke<void>("imap_outbox_delete", { account, id }),
  imapOutboxFlush: (account: string) => invoke<FlushResult>("imap_outbox_flush", { account }),
  spamGetConfig: () => invoke<SpamConfig>("spam_get_config"),
  spamSetConfig: (config: SpamConfig) => invoke<SpamConfig>("spam_set_config", { config }),
  spamStatus: () => invoke<SpamStatus>("spam_status"),
  spamWipeData: () => invoke<void>("spam_wipe_data"),
  prioSet: (key: string, level: number) => invoke<void>("prio_set", { key, level }),
  prioGet: (keys: string[]) => invoke<Record<string, number>>("prio_get", { keys }),
  contactsSuggest: (query: string) => invoke<{ email: string; name: string }[]>("contacts_suggest", { query }),
  contactsRemember: (list: string) => invoke<number>("contacts_remember", { list }),
  contactsList: () => invoke<{ email: string; name: string }[]>("contacts_list"),
  contactsDelete: (email: string) => invoke<void>("contacts_delete", { email }),
  contactsHarvest: () => invoke<number>("contacts_harvest"),
  contactsClear: () => invoke<void>("contacts_clear"),
  composeBackupSet: (json: string) => invoke<void>("compose_backup_set", { json }),
  composeBackupGet: () => invoke<string | null>("compose_backup_get"),
  composeBackupClear: () => invoke<void>("compose_backup_clear"),
  spamLog: () =>
    invoke<SpamLogEntry[]>("spam_log").then((v) =>
      v.map((e) => ({
        ...e,
        subject: cleanDisplay(e.subject, 120),
        sender: cleanDisplay(e.sender, 80),
        snippet: cleanDisplay(e.snippet, 200),
        reason: cleanDisplay(e.reason, 400),
      })),
    ),
  spamScanNow: () => invoke<SpamScanOutcome>("spam_scan_now"),
  spamTrain: (items: TrainItem[], isSpam: boolean) => invoke<number>("spam_train", { items, isSpam }),
  spamBootstrap: () => invoke<{ spam: number; ham: number }>("spam_bootstrap"),
  /** Decyzja z dziennika filtra: do Spamu albo „to nie spam” (wiadomość wraca do Odebranych). */
  spamDecide: (id: string, isSpam: boolean) => invoke<void>("spam_decide", { id, isSpam }),
  spamRefreshLists: () => invoke<number>("spam_refresh_lists"),
  imapAccounts: () => invoke<ImapAccount[]>("imap_accounts"),
  /** Znany dostawca według adresu: serwery, wskazówka albo powód, dla którego konta nie da się dodać. */
  imapPreset: (email: string) => invoke<MailPreset>("imap_preset", { email }),
  imapDetect: (email: string) => invoke<MailServers>("imap_detect", { email }),
  imapSettings: (account: string) => invoke<MailServers>("imap_settings", { account }),
  imapLogin: (email: string, password: string, settings: MailServers | null, receiveOnly: boolean) =>
    invoke<ImapAccount>("imap_login", { email, password, settings, receiveOnly }),
  imapFolders: async (account: string) => (await invoke<ImapFolder[]>("imap_folders", { account })).map(cleanFolder),
  imapFolderCreate: async (account: string, name: string) => cleanFolder(await invoke<ImapFolder>("imap_folder_create", { account, name })),
  imapImport: (account: string, folder: string, dataBase64: string) => invoke<void>("imap_import", { account, folder, dataBase64 }),
  imapList: (account: string, folder: string, offset: number) => invoke<ImapPage>("imap_list", { account, folder, offset }).then(cleanPage),
  /** Ostatnio widziana lista folderu z zaszyfrowanej bazy (tylko przy włączonym trybie offline). */
  imapListCached: (account: string, folder: string) => invoke<ImapPage | null>("imap_list_cached", { account, folder }).then((p) => (p ? cleanPage(p) : null)),
  imapSearch: (account: string, folder: string, query: string) => invoke<ImapPage>("imap_search", { account, folder, query }).then(cleanPage),
  /** Trafienia znane bez serwera (od razu); pełne wyniki daje `imapSearch`. */
  imapSearchCached: (account: string, folder: string, query: string) =>
    invoke<ImapRow[]>("imap_search_cached", { account, folder, query }).then((rows) => cleanPage({ rows, next: null, total: rows.length }).rows),
  imapSearchAttachments: (account: string, folder: string, query: string) =>
    invoke<ImapPage>("imap_search_attachments", { account, folder, query }).then(cleanPage),
  /** Foldery, skrzynka odbiorcza i liczniki w jednym połączeniu – pierwszy ekran po uruchomieniu. */
  imapStart: async (account: string) => {
    const s = await invoke<ImapStart>("imap_start", { account });
    return { ...s, folders: s.folders.map(cleanFolder), page: cleanPage(s.page) };
  },
  gmailNotice: () => invoke<GmailNotice | null>("gmail_notice"),
  gmailNoticeDone: () => invoke<void>("gmail_notice_done"),
  imapLogout: (account: string) => invoke<void>("imap_logout", { account }),
  /** Ostatnio widziana lista (zaszyfrowana baza) – do pokazania, zanim odpowie serwer. */
  startCacheGet: async <T,>(key: string): Promise<T | null> => {
    const j = await invoke<string | null>("start_cache_get", { key });
    return j ? JSON.parse(j) as T : null;
  },
  startCachePut: (key: string, value: unknown) => invoke<void>("start_cache_put", { key, json: JSON.stringify(value) }),
  imapSend: (account: string, msg: OutgoingMessage) => invoke<{ warning: string | null }>("imap_send", { account, msg }),
  imapCounts: (account: string) => invoke<{ name: string; unseen: number }[]>("imap_counts", { account }),
  imapGet: async (account: string, folder: string, uid: number) => cleanMsg(await invoke<ImapMsg>("imap_get", { account, folder, uid })),
  /** Zapamiętana kopia wiadomości (od razu, bez serwera) albo null. Po pokazaniu trzeba ją potwierdzić przez `imapCheck`. */
  imapGetCached: async (account: string, folder: string, uid: number, dateMs: number) => {
    const m = await invoke<ImapMsg | null>("imap_get_cached", { account, folder, uid, dateMs });
    return m ? cleanMsg(m) : null;
  },
  imapCheck: (account: string, folder: string, uid: number, messageId: string) =>
    invoke<{ same: boolean; starred: boolean }>("imap_check", { account, folder, uid, messageId }),
  imapPrefetch: (account: string, folder: string, uid: number) => invoke<boolean>("imap_prefetch", { account, folder, uid }),
  /** Pozostałe wiadomości rozmowy (do dymków), także własne odpowiedzi z „Wysłanych”. */
  imapTalk: (account: string, folder: string, uids: number[], messageId: string, references: string) =>
    invoke<TalkItem[]>("imap_talk", { account, folder, uids, messageId, references })
      .then((l) => l.map((i) => ({ ...i, from: cleanDisplay(i.from, 200), msg: i.msg ? cleanMsg(i.msg) : null }))),
  imapAct: (account: string, folder: string, uid: number, action: string) => invoke<ImapActOut>("imap_act", { account, folder, uid, action }),
  /** Jedna akcja na wielu wiadomościach folderu, jednym poleceniem. */
  imapActMany: (account: string, folder: string, uids: number[], action: string) => invoke<ImapActOut>("imap_act_many", { account, folder, uids, action }),
  imapMove: (account: string, folder: string, uids: number[], target: string) => invoke<ImapActOut>("imap_move", { account, folder, uids, target }),
  imapSaveDraft: (account: string, msg: OutgoingMessage, oldUid: number | null) => invoke<number>("imap_save_draft", { account, msg, oldUid }),
  imapDeleteDraft: (account: string, uid: number) => invoke<void>("imap_delete_draft", { account, uid }),
  notifyStatus: () => invoke<NotifyStatus>("notify_status"),
  /** Android: pyta o zgodę na powiadomienia, a gdy system już nie pyta – otwiera ustawienia. */
  notifyAsk: () => invoke<void>("notify_ask"),
  bgConfigure: (mode: BgMode, notify: boolean, content: boolean) => invoke<void>("bg_configure", { mode, notify, content }),
  bgOpen: (what: "battery" | "autostart") => invoke<void>("bg_open", { what }),
  remindersSet: (items: { at: number; title: string; text: string }[]) => invoke<void>("reminders_set", { items }),
  notifySettings: () => invoke<void>("notify_settings"),
  testNotification: () => invoke<void>("test_notification"),
  /** Android: kolor pasków systemu (stanu i nawigacji) zgodny z motywem. */
  setSystemBars: (color: string, dark: boolean) => invoke<void>("set_system_bars", { color, dark }),
  /** Android: chowa aplikację (jak przycisk ekranu głównego), poczta zostaje otwarta. */
  moveToBackground: () => invoke<void>("move_to_background"),
  setBackground: (enabled: boolean) => invoke<void>("set_background", { enabled }),
  setCloseMinimize: (minimize: boolean) => invoke<void>("set_close_minimize", { minimize }),
  weatherSearch: (query: string) => invoke<Place[]>("weather_search", { query }),
  weatherGet: (lat: number, lon: number) => invoke<WeatherData>("weather_get", { lat, lon }),
  openCalendarWindow: (prefill?: string) => invoke<void>("open_calendar_window", { prefill: prefill ?? null }),
  printPage: () => invoke<void>("print_page"),
  imapIdleSet: (accounts: string[]) => invoke<void>("imap_idle_set", { accounts }),
  imapIcs: (account: string, folder: string, uid: number, index: number) => invoke<string>("imap_ics", { account, folder, uid, index }),
  calExport: (text: string) => invoke<string>("cal_export", { text }),
  imapPreviewPdf: (account: string, folder: string, uid: number, index: number) => invoke<PdfPreview>("imap_preview_pdf", { account, folder, uid, index }),
  autoreplyGet: () => invoke<import("./AutoReplySettings").AutoReplyCfg>("autoreply_get"),
  autoreplySet: (cfg: import("./AutoReplySettings").AutoReplyCfg) => invoke<void>("autoreply_set", { cfg }),
  calTakePrefill: () => invoke<string | null>("cal_take_prefill"),
  closeCalendarWindow: () => invoke<void>("close_calendar_window"),
  quitApp: () => invoke<void>("quit_app"),
  backgroundState: () => invoke<boolean>("background_state"),
  backupExport: (settings: Record<string, string>) => invoke<string>("backup_export", { settings }),
  backupImport: (json: string) =>
    invoke<{ contacts: number; flags: number; rules: number; events: number; settings: Record<string, string> }>("backup_import", { json }),
  syncGet: () => invoke<string | null>("sync_get"),
  syncSet: (dir: string) => invoke<string | null>("sync_set", { dir }),
  syncRun: () => invoke<{ contacts: number; flags: number; rules: number; events: number; path: string }>("sync_run"),
  imapScheduleMessage: (account: string, msg: OutgoingMessage, sendAtMs: number) =>
    invoke<number>("imap_schedule_message", { account, msg, sendAtMs }),
  scheduleList: (account: string) => invoke<SchedItem[]>("schedule_list", { account }),
  scheduleDelete: (account: string, id: number) => invoke<void>("schedule_delete", { account, id }),
  scheduleRelease: () => invoke<string[]>("schedule_release"),
  showNotification: (title: string, body: string) => invoke<void>("show_notification", { title, body }),
  rulesList: () => invoke<{ id: number; field: string; needle: string; action: string }[]>("rules_list"),
  rulesAdd: (field: string, needle: string, action: string) => invoke<number>("rules_add", { field, needle, action }),
  rulesDelete: (id: number) => invoke<void>("rules_delete", { id }),
  setUnread: (count: number) => invoke<void>("set_unread", { count }),
  cacheStatus: () => invoke<CacheStatus>("cache_status"),
  setOfflineEnabled: (enabled: boolean) => invoke<CacheStatus>("set_offline_enabled", { enabled }),
  clearCache: () => invoke<CacheStatus>("clear_cache"),
  getSenderLists: () => invoke<SenderLists>("get_sender_lists"),
  addSenderRule: (kind: "blocked" | "allowed", entry: string) => invoke<string>("add_sender_rule", { kind, entry }),
  removeSenderRule: (kind: "blocked" | "allowed", entry: string) => invoke<void>("remove_sender_rule", { kind, entry }),
  setThreadSafe: (id: string, safe: boolean) => invoke<void>("set_thread_safe", { id, safe }),
  fetchImage: (url: string) => invoke<string>("fetch_image", { url }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  imapPoll: (account: string, notifyEnabled: boolean, showContent: boolean) =>
    invoke<{ moved: number; notified: number; newCount: number; unread: number; idle: boolean }>("imap_poll", { account, notifyEnabled, showContent }),
  calRange: (fromMs: number, toMs: number) => invoke<CalEvent[]>("cal_range", { fromMs, toMs }),
  calSave: (event: CalEvent) => invoke<number>("cal_save", { event }).then(calChanged),
  calDelete: (id: number) => invoke<void>("cal_delete", { id }).then(calChanged),
  calRecurring: () => invoke<CalEvent[]>("cal_recurring"),
  calMark: (id: number, occMs: number) => invoke<void>("cal_mark", { id, occMs }),
  calDue: (nowMs: number) => invoke<CalEvent[]>("cal_due", { nowMs }),
  rulesApply: (dryRun: boolean) =>
    invoke<{ checked: number; affected: number; done: number; failed: number }>("rules_apply", { dryRun }),
  imapPreview: (account: string, folder: string, uid: number, index: number) =>
    invoke<{ dataUrl: string }>("imap_preview", { account, folder, uid, index }),
  imapDownload: (account: string, folder: string, uid: number, index: number, name: string) =>
    invoke<SavedFile>("imap_download", { account, folder, uid, index, name }),
  translateKeys: () => invoke<{ deepl: boolean; google: boolean; microsoft: boolean }>("translate_keys"),
  translateSetKey: (provider: string, key: string, region?: string) => invoke<void>("translate_set_key", { provider, key, region: region ?? null }),
  translateClearKey: (provider: string) => invoke<void>("translate_clear_key", { provider }),
  translateConsent: () => invoke<{ enabled: boolean; granted: string[] }>("translate_consent"),
  translateSetEnabled: (enabled: boolean) => invoke<{ enabled: boolean; granted: string[] }>("translate_set_enabled", { enabled }),
  translateGrant: (provider: string) => invoke<{ enabled: boolean; granted: string[] }>("translate_grant", { provider }),
  translateRevoke: () => invoke<{ enabled: boolean; granted: string[] }>("translate_revoke"),
  translateText: (text: string, provider: string) => invoke<{ translated: string; truncated: boolean }>("translate_text", { text, provider }),
  getSignature: () => invoke<string>("get_signature"),
  setSignature: (text: string) => invoke<void>("set_signature", { text }),
  getSignatures: () => invoke<Record<string, string>>("get_signatures"),
  setSignatureFor: (account: string, text: string | null) => invoke<void>("set_signature_for", { account, text }),
  imapSnoozeAdd: (account: string, folder: string, uid: number, subject: string, wakeMs: number) =>
    invoke<void>("imap_snooze_add", { account, folder, uid, subject, wakeMs }),
  imapSnoozeList: (account: string) => invoke<{ folder: string; uid: number; subject: string; wakeMs: number }[]>("imap_snooze_list", { account }),
  imapSnoozeDue: (account: string) => invoke<{ folder: string; uid: number; subject: string; wakeMs: number }[]>("imap_snooze_due", { account }),
  imapSnoozeDone: (account: string, folder: string, uid: number) => invoke<void>("imap_snooze_done", { account, folder, uid }),
  checkUpdate: () => invoke<UpdateInfo>("check_update"),
  installUpdate: () => invoke<string>("install_update"),
  rollbackUpdate: () => invoke<void>("rollback_update"),
  updateState: () => invoke<UpdateState>("update_state"),
  restartApp: () => invoke<void>("restart_app"),
  imapSource: (account: string, folder: string, uid: number) => invoke<MailSource>("imap_source", { account, folder, uid }),
  muteThread: (account: string, item: string, on: boolean) => invoke<void>("mute_thread", { account, item, on }),
  muteStatus: (account: string, items: string[]) => invoke<string[]>("mute_status", { account, items }),
  spellLoad: (lang: string) => invoke<void>("spell_load", { lang }),
  spellCheck: (words: string[], own: string[]) => invoke<string[]>("spell_check", { words, own }),
  spellSuggest: (word: string) => invoke<string[]>("spell_suggest", { word }),
  spellClose: () => invoke<void>("spell_close"),
  lockStatus: () => invoke<boolean>("lock_status"),
  lockSet: (current: string | null, pin: string) => invoke<void>("lock_set", { current, pin }),
  lockClear: (current: string) => invoke<void>("lock_clear", { current }),
  lockVerify: (pin: string) => invoke<boolean>("lock_verify", { pin }),
  lockBioStatus: () => invoke<{ available: boolean; on: boolean }>("lock_bio_status"),
  lockBioEnable: (pin: string) => invoke<boolean>("lock_bio_enable", { pin }),
  lockBioDisable: () => invoke<void>("lock_bio_disable"),
  lockBioUnlock: () => invoke<boolean>("lock_bio_unlock"),
  widgetSync: (account: string, unseen: number, rows: { from: string; subject: string; dateMs: number; unread: boolean }[]) =>
    invoke<boolean>("widget_sync", { account, unseen, rows }),
  sharePending: () => invoke<boolean>("share_pending"),
  shareTake: () => invoke<SharedIn | null>("share_take"),
  lockEngage: () => invoke<boolean>("lock_engage"),
  imapSenderSpam: (account: string, email: string, apply: boolean) =>
    invoke<{ found: number; moved: number; more: boolean }>("imap_sender_spam", { account, email, apply }),
  lockState: () => invoke<boolean>("lock_state"),
  pgpStatus: () => invoke<PgpStatus>("pgp_status"),
  pgpKeys: () => invoke<PgpKey[]>("pgp_keys"),
  pgpGenerate: (name: string, email: string, passphrase: string) => invoke<string>("pgp_generate", { name, email, passphrase }),
  pgpImport: (text: string | null, dataBase64: string | null) => invoke<PgpImport>("pgp_import", { text, dataBase64 }),
  pgpImportImapAtt: (account: string, folder: string, uid: number, index: number) =>
    invoke<PgpImport>("pgp_import_imap_att", { account, folder, uid, index }),
  pgpExportPublic: (fingerprint: string) => invoke<string>("pgp_export_public", { fingerprint }),
  pgpSaveKey: (fingerprint: string, secret: boolean, passphrase: string | null) =>
    invoke<SavedFile>("pgp_save_key", { fingerprint, secret, passphrase }),
  pgpDelete: (fingerprint: string) => invoke<void>("pgp_delete", { fingerprint }),
  pgpForget: () => invoke<void>("pgp_forget"),
  pgpCheckRecipients: (account: string, to: string, cc: string, bcc: string) =>
    invoke<PgpRecipients>("pgp_check_recipients", { account, to, cc, bcc }),
  pgpOpenImap: (account: string, folder: string, uid: number, passphrase: string | null) =>
    invoke<PgpOpened>("pgp_open_imap", { account, folder, uid, passphrase }),
  pgpSaveAttachment: (name: string, dataBase64: string) => invoke<SavedFile>("pgp_save_attachment", { name, dataBase64 }),
};

/** Podgląd PDF: strony jako obrazki PNG (data URL). */
export interface PdfPreview { pages: string[]; more: boolean }

export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return "Nieznany błąd";
}
