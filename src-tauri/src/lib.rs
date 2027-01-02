mod pdfview;
mod autoreply;
mod printing;
mod background;
// Poza Androidem używane częściowo (testy i wspólna lista ogłoszonych wiadomości).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod bgcheck;
#[cfg(target_os = "linux")]
mod sni;
#[cfg(target_os = "android")]
mod android;
mod weather;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod widget;
mod share;
mod backup;
mod calendar;
mod calwin;
mod badge;
mod blocklist;
mod commands;
mod dbkey;
mod compose;
mod dbsafe;
mod dismissed;
mod filetype;
mod gone;
mod mailinfo;
mod pgp;
mod pgp_mail;
mod pgp_send;
mod lock;
mod later;
mod launcher;
mod notify;
mod phishing;
mod remote;
mod rules;
mod safety;
mod scan;
mod secrets;
mod signature;
mod imap_body;
mod imap_io;
mod mailtext;
mod net;
mod imap_proto;
mod spam;
mod spell;
mod spam_io;
mod store;
mod privfs;
mod blobmig;
mod prio;
mod contacts;
mod consent;
mod translate;
mod update;

/// Otwiera bazę. Zapamiętuje wyliczony klucz w tym samym sejfie co klucz bazy, żeby następne uruchomienia nie liczyły
/// go od nowa. Do otwarcia bazy nadal potrzebny jest sejf systemu.
fn open_store(dir: &std::path::Path, key: &str) -> store::Store {
    let raw = secrets::get("db_raw").ok().flatten();
    let s = store::Store::open_with(dir, key, raw.as_deref());
    if let Some(salt) = store::Store::salt(dir) {
        if !raw.is_some_and(|r| dbkey::raw_matches(&r, &salt)) {
            let key = key.to_string();
            std::thread::spawn(move || {
                if let Some(r) = dbkey::derive_raw(&key, &salt) {
                    let _ = secrets::set("db_raw", &r);
                }
            });
        }
    }
    s
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Obejście znanych problemów renderowania WebKitGTK (biała/pusta ramka)
    // na części sterowników GPU. Można nadpisać: WEBKIT_DISABLE_DMABUF_RENDERER=0.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    // Duże bufory (załączniki) osobno od reszty pamięci i najwyżej dwie areny: po zwolnieniu wracają do systemu.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn mallopt(param: i32, value: i32) -> i32;
        }
        const M_MMAP_THRESHOLD: i32 = -3;
        const M_ARENA_MAX: i32 = -8;
        // SAFETY: wywoływane na samym początku, zanim powstaną inne wątki.
        unsafe {
            mallopt(M_MMAP_THRESHOLD, 128 * 1024);
            mallopt(M_ARENA_MAX, 2);
        }
    }

    // Jedna kopia aplikacji: drugie uruchomienie (np. z przypiętego skrótu) tylko pokazuje okno pierwszej.
    let instance = background::single_instance();

    let builder = tauri::Builder::default();
    // Android: most do systemu (otwieranie adresów, instalacja aktualizacji, powiadomienia).
    #[cfg(target_os = "android")]
    let builder = builder.plugin(android::init());

    builder
        .on_window_event(|window, event| {
            // Zamknięcie okna zostawia aplikację w zasobniku (poczta i powiadomienia działają dalej).
            #[cfg(desktop)]
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    match background::close_action() {
                        background::CloseAction::Hide => {
                            api.prevent_close();
                            let _ = window.hide();
                        }
                        background::CloseAction::Minimize => {
                            api.prevent_close();
                            let _ = window.minimize();
                        }
                        background::CloseAction::Quit => {}
                    }
                }
            }
            #[cfg(mobile)]
            let _ = (window, event);
        })
        .manage(net::AppState::new())
        .manage(calwin::CalPrefill::default())
        .manage(notify::ImapSeen::default())
        .manage(spam_io::SpamState::default())
        .setup(move |app| {
            use tauri::Manager;
            if let Some(l) = instance {
                background::serve(app.handle().clone(), l);
            }
            background::init_tray(app.handle());
            background::install_launcher(app.handle());
            // Katalogi aplikacji (konfiguracja, dane, pamięć podręczna) są dostępne tylko dla właściciela.
            for d in [app.path().app_config_dir(), app.path().app_data_dir(), app.path().app_cache_dir()].into_iter().flatten() {
                let _ = privfs::ensure_private_dir(&d);
            }
            // Android: sekrety w prywatnym katalogu aplikacji (musi być ustawione przed pierwszym użyciem).
            #[cfg(target_os = "android")]
            if let Ok(dir) = app.path().app_data_dir() {
                secrets::set_dir(dir.join("vault"));
            }
            // Własny, odizolowany pęk kluczy OpenPGP (osobny od ~/.gnupg użytkownika).
            if let Ok(dir) = app.path().app_data_dir() {
                pgp::set_home(dir.join("gnupg"));
            }
            // Baza lokalna: jeśli nie da się jej otworzyć, aplikacja działa dalej tylko online.
            // Klucz szyfrowania bazy leży w pęku kluczy systemu (jak tokeny), nigdy na dysku obok bazy.
            let key = match secrets::get("db_key") {
                Ok(Some(k)) => Some(k),
                Ok(None) => {
                    let k = net::random_urlsafe(32);
                    secrets::set("db_key", &k).ok().map(|_| k)
                }
                Err(_) => None,
            };
            let store = match (app.path().app_data_dir(), key) {
                (Ok(dir), Some(k)) => open_store(&dir.join("cache"), &k),
                _ => store::Store::disabled(),
            };
            gone::run(app.handle(), &store, app.state::<net::AppState>().http.clone());
            app.manage(store);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::spam_get_config,
            commands::spam_set_config,
            commands::spam_status,
            commands::spam_log,
            commands::prio_set,
            commands::prio_get,
            commands::contacts_suggest,
            commands::contacts_remember,
            commands::contacts_list,
            commands::contacts_delete,
            commands::contacts_clear,
            commands::contacts_harvest,
            commands::compose_backup_set,
            commands::compose_backup_get,
            commands::compose_backup_clear,
            commands::spam_wipe_data,
            translate::translate_consent,
            translate::translate_set_enabled,
            translate::translate_grant,
            translate::translate_revoke,
            commands::spam_train,
            commands::spam_refresh_lists,
            imap_io::imap_accounts,
            imap_io::imap_preset,
            imap_io::imap_detect,
            imap_io::imap_settings,
            imap_io::imap_folder_create,
            imap_io::imap_import,
            imap_io::spam_scan_now,
            imap_io::spam_bootstrap,
            imap_io::spam_decide,
            imap_io::rules_apply,
            gone::gmail_notice,
            gone::gmail_notice_done,
            imap_io::imap_login,
            imap_io::imap_logout,
            imap_io::imap_folders,
            imap_io::imap_list,
            imap_io::imap_get,
            imap_io::imap_source,
            imap_io::imap_act,
            imap_io::imap_act_many,
            imap_io::imap_list_cached,
            imap_io::imap_search_cached,
            imap_io::imap_get_cached,
            imap_io::imap_check,
            imap_io::imap_prefetch,
            imap_io::imap_talk,
            imap_io::imap_search,
            imap_io::imap_send,
            imap_io::imap_outbox_queue,
            imap_io::imap_outbox_list,
            imap_io::imap_outbox_retry,
            imap_io::imap_outbox_delete,
            imap_io::imap_outbox_flush,
            imap_io::imap_download,
            imap_io::imap_preview,
            imap_io::imap_search_attachments,
            imap_io::imap_poll,
            translate::translate_text,
            translate::translate_keys,
            translate::translate_set_key,
            translate::translate_clear_key,
            imap_io::imap_move,
            imap_io::imap_save_draft,
            imap_io::imap_delete_draft,
            imap_io::imap_counts,
            imap_io::imap_start,
            commands::start_cache_get,
            commands::start_cache_put,
            commands::test_notification,
            commands::notify_status,
            commands::notify_ask,
            commands::notify_settings,
            commands::bg_configure,
            commands::reminders_set,
            commands::bg_open,
            commands::show_notification,
            background::set_background,
            background::set_close_minimize,
            background::set_system_bars,
            background::move_to_background,
            background::quit_app,
            weather::weather_search,
            weather::weather_get,
            background::background_state,
            background::set_unread,
            backup::backup_export,
            backup::backup_import,
            later::schedule_list,
            later::schedule_delete,
            later::schedule_release,
            imap_io::imap_schedule_message,
            later::imap_snooze_add,
            later::imap_snooze_list,
            later::imap_snooze_due,
            later::imap_snooze_done,
            commands::get_signatures,
            commands::set_signature_for,
            rules::rules_list,
            rules::rules_add,
            rules::rules_delete,
            commands::cache_status,
            commands::set_offline_enabled,
            commands::clear_cache,
            commands::set_thread_safe,
            commands::get_sender_lists,
            commands::add_sender_rule,
            commands::remove_sender_rule,
            commands::fetch_image,
            commands::open_url,
            commands::mute_thread,
            imap_io::imap_sender_spam,
            commands::mute_status,
            spell::spell_load,
            spell::spell_check,
            spell::spell_suggest,
            spell::spell_close,
            lock::lock_status,
            lock::lock_set,
            lock::lock_clear,
            lock::lock_verify,
            lock::lock_engage,
            lock::lock_state,
            lock::lock_bio_status,
            lock::lock_bio_enable,
            lock::lock_bio_disable,
            lock::lock_bio_unlock,
            widget::widget_sync,
            share::share_pending,
            share::share_take,
            calendar::cal_range,
            calendar::cal_save,
            calendar::cal_delete,
            calendar::cal_due,
            calwin::open_calendar_window,
            printing::print_page,
            imap_io::imap_idle_set,
            autoreply::autoreply_get,
            autoreply::autoreply_set,
            commands::cal_export,
            imap_io::imap_preview_pdf,
            imap_io::imap_ics,
            calwin::cal_take_prefill,
            calwin::close_calendar_window,
            backup::sync_get,
            backup::sync_set,
            backup::sync_run,
            calendar::cal_recurring,
            calendar::cal_mark,
            commands::get_signature,
            commands::set_signature,
            update::check_update,
            update::install_update,
            update::rollback_update,
            update::update_state,
            update::restart_app,
            pgp_mail::pgp_status,
            pgp_mail::pgp_keys,
            pgp_mail::pgp_generate,
            pgp_mail::pgp_import,
            pgp_mail::pgp_import_imap_att,
            pgp_mail::pgp_export_public,
            pgp_mail::pgp_save_key,
            pgp_mail::pgp_delete,
            pgp_mail::pgp_forget,
            pgp_mail::pgp_check_recipients,
            pgp_mail::pgp_open_imap,
            pgp_mail::pgp_save_attachment,
        ])
        .build(tauri::generate_context!())
        .expect("nie udało się uruchomić RustMail")
        .run(|_app, event| {
            // Przy zamknięciu aplikacji gpg-agent zapomina hasła kluczy (nie zostają odblokowane w tle).
            if let tauri::RunEvent::Exit = event {
                if let Ok(g) = pgp::gpg() {
                    g.stop_agent();
                }
            }
        });
}
