//! Testy: serwer udawany (zawsze) i prawdziwy (docs/TESTY_SERWER.md).

use super::*;

#[cfg(test)]
mod idle_tests {
    use super::*;

    /// Serwer z podanymi odpowiedziami: po każdej odebranej linii wysyła następną porcję.
    fn server(replies: Vec<&'static str>) -> (Conn, tokio::task::JoinHandle<Vec<String>>) {
        let (a, b) = tokio::io::duplex(4096);
        let (r, w) = tokio::io::split(a);
        let conn = Conn::new(r, w);
        let job = tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(b);
            let mut r = BufReader::new(r);
            let mut got = Vec::new();
            for reply in replies {
                let mut l = String::new();
                r.read_line(&mut l).await.unwrap();
                got.push(l.trim().to_string());
                w.write_all(reply.as_bytes()).await.unwrap();
            }
            got
        });
        (conn, job)
    }

    const LONG: Duration = Duration::from_secs(20);

    #[tokio::test]
    async fn stop_ends_idle_cleanly_and_connection_is_reusable() {
        let (mut c, job) = server(vec!["+ idling\r\n", "A0001 OK\r\n", "* 5 EXISTS\r\nA0002 OK\r\n", "+ idling\r\n* 6 EXISTS\r\n", "A0003 OK\r\n"]);
        let (tx, rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = tx.send(true);
            std::future::pending::<()>().await;
        });
        assert!(!c.idle_until(LONG, Some(rx)).await.unwrap());
        assert_eq!(c.select("INBOX").await.unwrap(), 5);
        assert!(c.idle_until(LONG, None).await.unwrap());
        assert_eq!(job.await.unwrap(), ["A0001 IDLE", "DONE", "A0002 SELECT \"INBOX\"", "A0003 IDLE", "DONE"]);
    }

    #[tokio::test]
    async fn mail_announced_during_another_command_is_not_lost() {
        let (mut c, _job) = server(vec!["* 7 EXISTS\r\nA0001 OK\r\n", "+ idling\r\n", "A0002 OK\r\n", "+ idling\r\n", "A0003 OK\r\n"]);
        c.cmd("NOOP").await.unwrap();
        assert!(c.idle_until(LONG, None).await.unwrap());
        // Zgłoszone raz – następne czekanie jest już spokojne.
        assert!(!c.idle_until(Duration::from_millis(50), None).await.unwrap());
    }

    #[tokio::test]
    async fn closed_connection_is_an_error() {
        let (mut c, _job) = server(vec!["+ idling\r\n"]);
        assert!(c.idle_until(LONG, None).await.is_err());
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;

    #[test]
    fn accounts_saved_by_older_versions_still_work() {
        let old = r#"[{"email":"a@wp.pl","password":"x","host":"imap.wp.pl"}]"#;
        let c = serde_json::from_str::<Vec<Creds>>(old).unwrap().remove(0);
        assert_eq!((c.user(), c.smtp_host().as_str()), ("a@wp.pl", "smtp.wp.pl"));
        assert_eq!((c.net.port, c.net.smtp_port, c.net.sec, c.net.smtp_sec), (993, 465, Sec::Tls, Sec::Tls));
        let back: Creds = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert!(back.net == c.net && back.password == "x");
    }

    #[test]
    fn offline_copies_are_used_only_without_connection() {
        let dir = std::env::temp_dir().join(format!("rm-offio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Store::open(&dir, &"k".repeat(43));
        let row = Row { uid: 5, from: "A <a@x.pl>".into(), subject: "T".into(), date_ms: 1, unread: true, starred: false, thread_key: "k".into() };
        let page = Page { rows: vec![row], next: Some(25), total: 30, offline: false, validity: 1 };
        let down = "Nie można połączyć z serwerem imap.x.pl: brak sieci";
        off_save(&s, "a@x.pl", "INBOX", &page);
        assert!(off_page(&s, "a@x.pl", "INBOX", down).is_none(), "tryb offline wyłączony");
        s.set_enabled(true).unwrap();
        off_save(&s, "a@x.pl", "INBOX", &page);
        let p = off_page(&s, "a@x.pl", "INBOX", down).unwrap();
        assert_eq!((p.rows[0].uid, p.next, p.offline), (5, None, true));
        assert!(off_page(&s, "a@x.pl", "INBOX", "Serwer odrzucił logowanie").is_none());
        let m = Msg {
            uid: 5, from: "A".into(), to: String::new(), cc: String::new(), subject: "T".into(), date_ms: 1, message_id: String::new(),
            references: String::new(), reply_to: String::new(), text: "treść".into(), html: String::new(), attachments: vec![], unread: false,
            starred: false, unsubscribe: None, auth: "verified".into(), verifier: "wp".into(), checks: Some(Default::default()),
            risk: crate::mailtext::Risk { level: "none".into(), score: 0, reasons: vec![] }, offline: false, safe_key: "w1".into(), dismissed: false,
        };
        let back: Msg = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!((back.text.as_str(), back.auth.as_str()), ("treść", "verified"));
        // Kopia z wersji 1.16 (bez wyniku weryfikacji) daje się odczytać, ale widać, że jest niepełna.
        let mut old = serde_json::to_value(&m).unwrap();
        old.as_object_mut().unwrap().remove("checks");
        assert!(serde_json::from_value::<Msg>(old).unwrap().checks.is_none());
        // Przenumerowany folder: kopie treści znikają, bo numery wskazywałyby inne wiadomości.
        keep_copy(&s, "a@x.pl", "INBOX", &m);
        save_page(&s, "a@x.pl", "INBOX", &page);
        assert!(s.mail_get("a@x.pl", "INBOX", 5).is_some() && ram_get("a@x.pl", "INBOX", 5).is_some());
        save_page(&s, "a@x.pl", "INBOX", &Page { validity: 2, ..page });
        assert!(s.mail_get("a@x.pl", "INBOX", 5).is_none() && ram_get("a@x.pl", "INBOX", 5).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_and_login_data() {
        let s = known_settings("x@icloud.com").unwrap();
        assert_eq!((s.smtp_port, s.smtp_sec), (587, Sec::Starttls));
        let c = Creds { email: "x@f.pl".into(), password: "zażółć".into(), net: Settings { user: "jan".into(), ..s } };
        assert_eq!(c.user(), "jan");
        assert_eq!(plain_token(&c), crate::compose::base64_encode("\0jan\0zażółć".as_bytes()));
    }
}

/// Testy z prawdziwym serwerem IMAP/SMTP; uruchamiane ręcznie według docs/TESTY_SERWER.md.
#[cfg(test)]
mod live_tests {
    use super::*;

    fn creds(user: &str, password: &str, sec: Sec) -> Creds {
        let tls = sec == Sec::Tls;
        Creds {
            email: "jan@rmtest.pl".into(),
            password: password.into(),
            net: Settings {
                host: "imap.rmtest.pl".into(),
                port: if tls { 993 } else { 143 },
                sec,
                user: user.into(),
                smtp_host: "smtp.rmtest.pl".into(),
                smtp_port: if tls { 465 } else { 587 },
                smtp_sec: sec,
            },
        }
    }

    #[tokio::test]
    #[ignore]
    async fn logs_in_with_both_kinds_of_encryption() {
        for c in [creds("", "tajne", Sec::Tls), creds("", "tajne", Sec::Starttls), creds("janek", "żółć 1", Sec::Tls), creds("janek", "żółć 1", Sec::Starttls)] {
            let mut conn = connect(&c).await.unwrap();
            assert!(conn.select("INBOX").await.is_ok());
            smtp_login(&c).await.unwrap().quit().await;
        }
        assert!(connect(&creds("", "zle", Sec::Tls)).await.err().unwrap().contains("odrzucił logowanie"));
        assert!(smtp_login(&creds("", "zle", Sec::Starttls)).await.err().unwrap().contains("Logowanie"));
        // Nazwa spoza certyfikatu i pomylone szyfrowanie nie przechodzą.
        let mut c = creds("", "tajne", Sec::Tls);
        c.net.host = "poczta.rmtest.pl".into();
        assert!(connect(&c).await.err().unwrap().contains("Certyfikat"));
        c.net = Settings { host: "imap.rmtest.pl".into(), port: 993, sec: Sec::Starttls, ..c.net };
        assert!(connect(&c).await.is_err());
        let s = imap_detect("jan@rmtest.pl".into()).await.unwrap();
        assert_eq!((s.host.as_str(), s.port, s.smtp_host.as_str(), s.smtp_port), ("imap.rmtest.pl", 993, "smtp.rmtest.pl", 465));
    }

    #[tokio::test]
    #[ignore]
    async fn light_download_gives_the_same_mail_as_whole() {
        let c = creds("", "tajne", Sec::Tls);
        let mut conn = connect(&c).await.unwrap();
        let (mut light, mut total) = (0, 0);
        let dir = std::env::var("RUSTMAIL_TEST_MAILS").unwrap();
        let folder = "Testy";
        let _ = conn.cmd("DELETE Testy").await;
        conn.ok("CREATE Testy").await.unwrap();
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        for f in files {
            let raw = std::fs::read(&f).unwrap();
            let uid = append_msg(&mut conn, folder, "\\Flagged", Some(1_000_000_000), &raw).await.unwrap().unwrap();
            conn.select(folder).await.unwrap();
            let b = fetch_whole(&mut conn, uid).await.unwrap();
            total += 1;
            let Some(a) = fetch_light(&mut conn, uid).await else { continue };
            light += 1;
            // Ostatni koniec wiersza należy do granicy części, a nie do treści.
            assert_eq!(a.text.trim_end(), b.text.trim_end(), "{f:?}");
            assert_eq!(a.html.trim_end(), b.html.trim_end(), "{f:?}");
            assert_eq!(a.flags, b.flags, "{f:?}");
            let (ha, hb) = (mailparse::parse_headers(&a.header).unwrap().0, mailparse::parse_headers(&b.header).unwrap().0);
            assert_eq!(ha.len(), hb.len());
            assert_eq!(ha.get_first_value("Subject"), hb.get_first_value("Subject"));
            let n = |v: &[Att]| v.iter().map(|a| (a.name.clone(), a.mime.clone())).collect::<Vec<_>>();
            assert_eq!(n(&a.atts), n(&b.atts), "{f:?}");
            let whole = mailparse::parse_mail(&raw).unwrap();
            for (i, x) in b.atts.iter().enumerate() {
                let one = attachment_inner(&mut conn, folder, uid, i).await.unwrap().unwrap();
                let mut want = find_att(&whole, &mut 0, i).unwrap();
                // Wyjęte z całości załączniki tekstowe miały doklejony koniec wiersza z granicy części.
                if want.len() == one.len() + 2 && want.ends_with(b"\r\n") {
                    want.truncate(one.len());
                }
                assert!(one == want, "{f:?} {i}");
                assert!(one.len().abs_diff(a.atts[i].size) <= 60 + x.size / 30, "{f:?}: {} / {}", one.len(), a.atts[i].size);
            }
            assert!(attachment_inner(&mut conn, folder, uid, b.atts.len()).await.unwrap().is_none());
        }
        println!("bez załączników: {light} z {total}");
        assert!(light >= 6);
        conn.ok("DELETE Testy").await.unwrap();
    }

    #[tokio::test]
    #[ignore]
    async fn connection_is_reused_and_replaced_when_broken() {
        let c = Creds { email: "pool@rmtest.pl".into(), net: Settings { user: "jan@rmtest.pl".into(), ..creds("", "", Sec::Tls).net }, password: "tajne".into() };
        let mut a = open(&c).await.unwrap();
        a.select("INBOX").await.unwrap();
        let n = a.n;
        a.bye().await;
        let mut b = open(&c).await.unwrap();
        assert!(b.n == n, "to samo połączenie");
        let _ = b.cmd("LOGOUT").await;
        b.bye().await;
        // Serwer zamknął połączenie – następne polecenie dostaje nowe, bez błędu.
        let mut d = open(&c).await.unwrap();
        assert!(d.n < n + 2 && d.select("INBOX").await.is_ok());
        let f = folders_of(&mut d).await.unwrap();
        let role = |r: &str| f.iter().find(|f| f.role == r).map(|f| f.label.clone());
        assert_eq!((role("sent"), role("spam")), (Some("Wysłane".into()), Some("Spam".into())));
        d.bye().await;
        pool_forget(&c.email);
        assert!(pool_take(&c.email).is_none());
    }

    #[tokio::test]
    #[ignore]
    async fn folders_import_search_and_moving() {
        let mut conn = connect(&creds("", "tajne", Sec::Tls)).await.unwrap();
        let _ = conn.cmd(&format!("DELETE {}", p::quote(&p::mutf7_encode("Import żółć")).unwrap())).await;
        let f = make_folder(&mut conn, "Import żółć").await.unwrap();
        assert_eq!(f.label, "Import żółć");
        assert_eq!(make_folder(&mut conn, "import ŻÓŁĆ").await.unwrap().name, f.name);
        let dir = std::env::var("RUSTMAIL_TEST_MAILS").unwrap();
        for m in ["00.eml", "06.eml"] {
            append_msg(&mut conn, &f.name, "\\Seen", Some(1_600_000_000), &std::fs::read(format!("{dir}/{m}")).unwrap()).await.unwrap();
        }
        let page = list_inner(&mut conn, &f.name, 0).await.unwrap();
        assert_eq!((page.rows.len(), page.rows[0].unread), (2, false));
        // Fraza jest tylko w załączniku dane.csv pierwszej wiadomości.
        let hit = search_att_inner(&mut conn, &f.name, "treść;1").await.unwrap();
        assert_eq!(hit.rows.iter().map(|r| r.uid).collect::<Vec<_>>(), [page.rows[1].uid]);
        assert_eq!(search_inner(&mut conn, &f.name, "temat:Zażółć").await.unwrap().rows.len(), 2);
        assert!(!fetch_preview(&mut conn, &f.name, page.rows[0].uid, 12_000).await.unwrap().text.is_empty());
        // Cała paczka jednym poleceniem; nieistniejący numer nie przeszkadza, a pary numerów pozwalają cofnąć.
        let all = [page.rows[0].uid, page.rows[1].uid, 9_999];
        let to = act_inner(&mut conn, &f.name, &all, "spam").await.unwrap();
        assert_eq!((to.folder.as_deref(), to.uids.len()), (Some("Spam"), 2));
        let back = move_msgs(&mut conn, "Spam", &to.uids.iter().map(|x| x.1).collect::<Vec<_>>(), &f.name).await.unwrap();
        assert_eq!(back.len(), 2);
        let page = list_inner(&mut conn, &f.name, 0).await.unwrap();
        assert!(page.rows.len() == 2 && page.validity > 0);
        let uids: Vec<u32> = page.rows.iter().map(|r| r.uid).collect();
        act_inner(&mut conn, &f.name, &uids, "unread").await.unwrap();
        // Pobranie z wyprzedzeniem nie oznacza jako przeczytanej; potwierdzenie kopii już tak.
        let c = creds("", "tajne", Sec::Tls);
        let m = prefetch_inner(&mut conn, &c, &f.name, uids[0]).await.unwrap().unwrap();
        assert!(m.unread && list_inner(&mut conn, &f.name, 0).await.unwrap().rows.iter().all(|r| r.unread));
        assert!(!check_inner(&mut conn, &f.name, uids[0], "<inna@x>").await.unwrap().same);
        assert!(!check_inner(&mut conn, &f.name, 9_999, &m.message_id).await.unwrap().same);
        assert!(check_inner(&mut conn, &f.name, uids[0], &m.message_id).await.unwrap().same);
        let after = list_inner(&mut conn, &f.name, 0).await.unwrap();
        assert!(!after.rows.iter().find(|r| r.uid == uids[0]).unwrap().unread);
        act_inner(&mut conn, &f.name, &uids, "trash").await.unwrap();
        assert!(list_inner(&mut conn, &f.name, 0).await.unwrap().rows.is_empty());
        conn.ok(&format!("DELETE {}", p::quote(&f.name).unwrap())).await.unwrap();
    }

    /// Odświeżanie listy pyta o same oznaczenia, a wynik jest taki sam jak przy pobraniu wszystkiego od nowa.
    #[tokio::test]
    #[ignore]
    async fn refreshing_asks_only_for_what_changed() {
        let c = Creds { email: "lekkie@rmtest.pl".into(), net: Settings { user: "jan@rmtest.pl".into(), ..creds("", "", Sec::Tls).net }, password: "tajne".into() };
        let mut a = open(&c).await.unwrap();
        let mut plain = connect(&creds("", "tajne", Sec::Tls)).await.unwrap();
        let _ = a.cmd("DELETE Lekkie").await;
        a.ok("CREATE Lekkie").await.unwrap();
        let mail = |i: u32| format!("From: Anna <a{i}@x.pl>\r\nSubject: Temat {i}\r\nDate: Fri, 01 Jan 2027 10:00:{i:02} +0100\r\nMessage-ID: <l{i}@x.pl>\r\n\r\nTreść").into_bytes();
        for i in 0..30 {
            append_msg(&mut a, "Lekkie", "", None, &mail(i)).await.unwrap();
        }
        let same = |x: &Page, y: &Page| serde_json::to_string(x).unwrap() == serde_json::to_string(y).unwrap();
        let first = list_inner(&mut a, "Lekkie", 0).await.unwrap();
        assert_eq!((first.rows.len(), first.rows[0].subject.as_str()), (PAGE as usize, "Temat 29"));
        // Bez zmian: w odpowiedzi nie ma żadnych nagłówków.
        let r = a.ok("FETCH 6:30 (UID FLAGS)").await.unwrap();
        assert!(r.untagged.iter().all(|u| u.lits.is_empty()) && heads_of(&a).unwrap().len() == PAGE as usize);
        // Zmiany z innego programu: nowa wiadomość, przeczytana, oznaczona i usunięta.
        append_msg(&mut plain, "Lekkie", "", None, &mail(30)).await.unwrap();
        act_inner(&mut plain, "Lekkie", &[first.rows[1].uid], "read").await.unwrap();
        act_inner(&mut plain, "Lekkie", &[first.rows[2].uid], "star").await.unwrap();
        act_inner(&mut plain, "Lekkie", &[first.rows[3].uid], "trash").await.unwrap();
        let (light, whole) = (list_inner(&mut a, "Lekkie", 0).await.unwrap(), list_inner(&mut plain, "Lekkie", 0).await.unwrap());
        assert!(same(&light, &whole));
        assert!(light.rows[0].subject == "Temat 30" && !light.rows[2].unread && light.rows[3].starred);
        // Folder założony od nowa ma te same numery, ale inne wiadomości.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        // Serwer rozłącza programy, które mają otwarty usuwany folder.
        a.select("INBOX").await.unwrap();
        plain.select("INBOX").await.unwrap();
        plain.ok("DELETE Lekkie").await.unwrap();
        plain.ok("CREATE Lekkie").await.unwrap();
        append_msg(&mut plain, "Lekkie", "", None, &mail(55)).await.unwrap();
        let (light, whole) = (list_inner(&mut a, "Lekkie", 0).await.unwrap(), list_inner(&mut plain, "Lekkie", 0).await.unwrap());
        assert!(same(&light, &whole) && light.rows[0].subject == "Temat 55");
        a.select("INBOX").await.unwrap();
        a.ok("DELETE Lekkie").await.unwrap();
        a.bye().await;
        pool_forget(&c.email);
        assert!(heads().lock().unwrap().keys().all(|k| k.0 != c.email));
    }

    /// Rozmowa: odpowiedzi z „Wysłanych” trafiają do dymków, a podobne identyfikatory i inne wątki – nie.
    #[tokio::test]
    #[ignore]
    async fn conversation_joins_both_sides() {
        let c = creds("", "tajne", Sec::Tls);
        let mut conn = connect(&c).await.unwrap();
        let sent = folders_of(&mut conn).await.unwrap().into_iter().find(|f| f.role == "sent").unwrap().name;
        let mail = |id: &str, head: &str, text: &str| format!("From: Jan <jan@rmtest.pl>\r\nSubject: Re: plan\r\nDate: Fri, 01 Jan 2027 10:00:00 +0100\r\nMessage-ID: <{id}>\r\nContent-Type: text/plain; charset=utf-8\r\n{head}\r\n{text}").into_bytes();
        append_msg(&mut conn, "INBOX", "", None, &mail("tk1@x.pl", "", "pytanie")).await.unwrap();
        append_msg(&mut conn, "INBOX", "", None, &mail("tk3@x.pl", "References: <tk1@x.pl> <tk2@x.pl>\r\n", "dziękuję")).await.unwrap();
        append_msg(&mut conn, &sent, "\\Seen", None, &mail("tk2@x.pl", "In-Reply-To: <tk1@x.pl>\r\n", "moja odpowiedź")).await.unwrap();
        append_msg(&mut conn, &sent, "\\Seen", None, &mail("inne@x.pl", "References: <tk1@x.pl.inny>\r\n", "obcy wątek")).await.unwrap();
        let page = list_inner(&mut conn, "INBOX", 0).await.unwrap();
        let (last, first) = (page.rows[0].uid, page.rows[1].uid);
        let t = talk_inner(&mut conn, &c, "INBOX", &[first], "<tk3@x.pl>", "<tk1@x.pl> <tk2@x.pl>", &|_, _| None).await.unwrap();
        let seen: Vec<_> = t.iter().map(|i| (i.mine, i.msg.as_ref().unwrap().text.trim().to_string())).collect();
        assert_eq!(seen, [(false, "pytanie".to_string()), (true, "moja odpowiedź".to_string())]);
        assert!(list_inner(&mut conn, "INBOX", 0).await.unwrap().rows.iter().take(2).all(|r| r.unread));
        // Z drugiej strony: otwarta własna odpowiedź pokazuje obie wiadomości odebrane, nie jako własne.
        let t = talk_inner(&mut conn, &c, &sent, &[], "<tk2@x.pl>", "<tk1@x.pl>", &|_, _| None).await.unwrap();
        assert!(t.len() == 2 && t.iter().all(|i| !i.mine && i.folder == "INBOX"));
        act_inner(&mut conn, "INBOX", &[first, last], "trash").await.unwrap();
    }

    #[tokio::test]
    #[ignore]
    async fn sends_and_keeps_a_copy() {
        for sec in [Sec::Tls, Sec::Starttls] {
            let c = creds("", "tajne", sec);
            let raw = b"From: jan@rmtest.pl\r\nTo: a@x.pl\r\nBcc: ukryty@x.pl\r\nSubject: Test\r\n\r\n.kropka\r\n";
            assert!(send_raw(&c, raw).await.unwrap().warning.is_none());
        }
    }
}
