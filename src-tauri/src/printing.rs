//! Drukowanie bieżącej wiadomości: otwiera systemowe okno drukowania (GTK), w którym można też wybrać „Drukuj do pliku” (PDF).
//! Co trafia na wydruk, decydują style @media print po stronie interfejsu – tylko otwarta wiadomość, bez pasków i przycisków.

#[cfg(mobile)]
#[tauri::command]
pub fn print_page(window: tauri::WebviewWindow) -> Result<(), String> {
    let _ = window;
    Err("Drukowanie nie jest dostępne na telefonie.".to_string())
}

#[cfg(desktop)]
#[tauri::command]
pub fn print_page(window: tauri::WebviewWindow) -> Result<(), String> {
    window
        .print()
        .map_err(|e| format!("Nie udało się otworzyć okna drukowania: {e}"))
}
