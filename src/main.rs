use anyhow::{bail, Context, Result};
use crossterm::event::{read, Event, KeyCode};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, ClearType};
use crossterm::{cursor, execute, queue, style, terminal};
use std::env;
use std::fs;
use std::io::{stderr, stdout, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const HEADER_ROWS: u16 = 1;

/// Retourne un emoji en fonction de l'extension du fichier
fn get_file_emoji(path: &Path) -> &'static str {
    if path.is_dir() {
        return "📁";
    }
    
    let ext = path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    
    match ext.as_str() {
        // Images
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "svg" | "ico" | "webp" => "🖼️",
        
        // Vidéos
        "mp4" | "avi" | "mkv" | "mov" | "wmv" | "flv" | "webm" => "🎬",
        
        // Audio
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => "🎵",
        
        // Documents
        "pdf" => "📕",
        "doc" | "docx" => "📘",
        "xls" | "xlsx" => "📊",
        "ppt" | "pptx" => "📙",
        "txt" | "md" | "rst" => "📄",
        
        // Code
        "rs" => "🦀",
        "py" => "🐍",
        "js" | "jsx" | "ts" | "tsx" => "📜",
        "html" | "htm" => "🌐",
        "css" | "scss" | "sass" => "🎨",
        "json" | "yaml" | "yml" | "toml" | "xml" => "⚙️",
        "c" | "cpp" | "cc" | "h" | "hpp" => "🔧",
        "java" => "☕",
        "go" => "🐹",
        "php" => "🐘",
        "rb" => "💎",
        "sh" | "bash" | "zsh" => "🐚",
        
        // Archives
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" => "📦",
        
        // Exécutables
        "exe" | "app" | "dmg" | "deb" | "rpm" => "⚡",
        
        // Base de données
        "db" | "sqlite" | "sql" => "🗄️",
        
        // Autres
        _ => "📄",
    }
}

#[derive(Debug, Clone)]
enum RootType {
    Current,
    System,
    Favorite,
}

#[derive(Debug, Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    depth: usize,
    expanded: bool,
    sel_index: Option<usize>, // position de sélection [1], [2], ...
    is_favorite: bool,
    root_type: Option<RootType>, // Some si c'est une entrée racine
}

fn get_favorites_path() -> PathBuf {
    let mut path = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    path.push(".xp_favorites");
    path
}

fn load_favorites() -> Vec<PathBuf> {
    let fav_path = get_favorites_path();
    if !fav_path.exists() {
        return Vec::new();
    }
    
    if let Ok(content) = fs::read_to_string(&fav_path) {
        content
            .lines()
            .map(|line| PathBuf::from(line.trim()))
            .filter(|p| p.exists())
            .collect()
    } else {
        Vec::new()
    }
}

fn save_favorites(favorites: &[PathBuf]) -> Result<()> {
    let fav_path = get_favorites_path();
    
    // Créer le fichier s'il n'existe pas
    if let Some(parent) = fav_path.parent() {
        fs::create_dir_all(parent)?;
    }
    
    let content = favorites
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&fav_path, content)?;
    Ok(())
}

fn build_full_tree(current_dir: &Path, favorites: &[PathBuf]) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();

    // Racine : Répertoire courant
    entries.push(Entry {
        path: current_dir.to_path_buf(),
        name: format!("📁 Répertoire courant ({})", current_dir.display()),
        is_dir: true,
        depth: 0,
        expanded: true,
        sel_index: None,
        is_favorite: false,
        root_type: Some(RootType::Current),
    });
    // Charger seulement le premier niveau
    let _ = build_dir_level(current_dir, 1, &mut entries, favorites);

    // Racine : Système (/)
    let system_root = PathBuf::from("/");
    if system_root.exists() {
        entries.push(Entry {
            path: system_root.clone(),
            name: "💾 Système (/)".to_string(),
            is_dir: true,
            depth: 0,
            expanded: false,
            sel_index: None,
            is_favorite: false,
            root_type: Some(RootType::System),
        });
        // Ne pas charger le contenu, juste marquer comme répertoire
    }

    // Racine : Favoris
    if !favorites.is_empty() {
        entries.push(Entry {
            path: PathBuf::from("__favorites__"),
            name: "⭐ Favoris".to_string(),
            is_dir: true,
            depth: 0,
            expanded: true,
            sel_index: None,
            is_favorite: false,
            root_type: Some(RootType::Favorite),
        });

        for fav in favorites {
            if fav.exists() {
                let name = fav
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| fav.to_string_lossy().to_string());
                
                entries.push(Entry {
                    path: fav.clone(),
                    name: name.clone(),
                    is_dir: fav.is_dir(),
                    depth: 1,
                    expanded: false,
                    sel_index: None,
                    is_favorite: true,
                    root_type: None,
                });
                // Ne pas charger le contenu automatiquement
            }
        }
    }

    Ok(entries)
}

/// Charge seulement un niveau de répertoire (non récursif)
fn build_dir_level(current: &Path, depth: usize, entries: &mut Vec<Entry>, favorites: &[PathBuf]) -> Result<()> {
    let read = match fs::read_dir(current) {
        Ok(r) => r,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                return Ok(());
            }
            return Err(e).with_context(|| format!("Reading directory {:?}", current));
        }
    };

    let mut dirs = Vec::new();
    let mut files = Vec::new();

    for ent in read {
        if let Ok(e) = ent {
            let p = e.path();
            let name = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();

            if p.is_dir() {
                dirs.push((p, name));
            } else {
                files.push((p, name));
            }
        }
    }

    dirs.sort_by_key(|(_, n)| n.clone());
    files.sort_by_key(|(_, n)| n.clone());

    for (p, n) in dirs.into_iter().chain(files.into_iter()) {
        let is_dir = p.is_dir();
        let is_fav = favorites.contains(&p);
        let entry = Entry {
            path: p.clone(),
            name: n,
            is_dir,
            depth,
            expanded: false,
            sel_index: None,
            is_favorite: is_fav,
            root_type: None,
        };
        entries.push(entry);
        // Ne pas appeler récursivement, on chargera à la demande
    }

    Ok(())
}

/// Expand un répertoire : charge ses enfants directs si pas encore fait
fn expand_dir(entries: &mut Vec<Entry>, idx: usize, favorites: &[PathBuf]) -> Result<()> {
    if !entries[idx].is_dir || entries[idx].expanded {
        return Ok(());
    }

    let path = entries[idx].path.clone();
    let depth = entries[idx].depth;
    
    // Vérifier si les enfants sont déjà chargés
    let has_children = if idx + 1 < entries.len() {
        entries[idx + 1].depth > depth
    } else {
        false
    };

    if !has_children {
        // Charger les enfants
        let mut new_entries = Vec::new();
        let _ = build_dir_level(&path, depth + 1, &mut new_entries, favorites);
        
        // Insérer après l'entrée courante
        for (offset, entry) in new_entries.into_iter().enumerate() {
            entries.insert(idx + 1 + offset, entry);
        }
    }

    entries[idx].expanded = true;
    Ok(())
}

/// Construit la liste des indices visibles selon expanded/depth
fn build_visible_indices(entries: &Vec<Entry>) -> Vec<usize> {
    let mut visible = Vec::new();
    let mut i = 0;
    while i < entries.len() {
        visible.push(i);
        if entries[i].is_dir && !entries[i].expanded {
            let depth = entries[i].depth;
            i += 1;
            while i < entries.len() && entries[i].depth > depth {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    visible
}

/// Replie un dossier et reset le expanded de tous ses enfants
fn collapse_dir(entries: &mut Vec<Entry>, idx: usize) {
    let depth = entries[idx].depth;
    entries[idx].expanded = false;
    let mut i = idx + 1;
    while i < entries.len() && entries[i].depth > depth {
        entries[i].expanded = false;
        i += 1;
    }
}

/// Met à jour les sel_index en fonction de l'ordre de sélection
fn recompute_selection_indices(entries: &mut Vec<Entry>, order: &Vec<usize>) {
    // Reset
    for e in entries.iter_mut() {
        e.sel_index = None;
    }

    for (pos, &idx) in order.iter().enumerate() {
        if idx < entries.len() {
            entries[idx].sel_index = Some(pos); // 0-based, on affichera +1
        }
    }
}

fn render_header(out: &mut impl Write, root: &Path) -> Result<()> {
    queue!(
        out,
        cursor::MoveTo(0, 0),
        terminal::Clear(ClearType::CurrentLine),
        style::SetAttribute(style::Attribute::Bold),
        style::SetBackgroundColor(style::Color::DarkGrey),
        style::SetForegroundColor(style::Color::White),
        style::Print(" xp - explorateur | ↑↓: nav  ←/→: repl./dépl.  [Space]: sélection  f: favori  Enter: valider  q: quit "),
        style::ResetColor,
        style::SetAttribute(style::Attribute::Reset),
    )?;

    // (optionnel) afficher le root
    // queue!(out, style::Print(format!(" [{}]", root.display())))?;

    Ok(())
}

fn render(
    entries: &Vec<Entry>,
    visible: &Vec<usize>,
    cursor_pos: usize,
    scroll_offset: usize,
    root: &Path,
) -> Result<()> {
    let mut out = stderr();
    let (_, term_height) = terminal::size().unwrap_or((80, 24));
    let viewport_rows = term_height.saturating_sub(HEADER_ROWS) as usize;

    // On ne clear plus tout l'écran, on part du coin haut-gauche
    queue!(
        out,
        cursor::Hide,
        cursor::MoveTo(0, 0),
        terminal::Clear(ClearType::FromCursorDown),
        style::ResetColor,
        style::SetAttribute(style::Attribute::Reset)
    )?;

    render_header(&mut out, root)?;

    if visible.is_empty() {
        out.flush()?;
        return Ok(());
    }

    let start = scroll_offset.min(visible.len().saturating_sub(1));
    let end = (start + viewport_rows).min(visible.len());

    for (line_idx, vis_idx) in (start..end).enumerate() {
        let i = visible[vis_idx];
        let e = &entries[i];
        let y = HEADER_ROWS + line_idx as u16;

        // Clear seulement la ligne où on va écrire
        queue!(
            out,
            cursor::MoveTo(0, y),
            terminal::Clear(ClearType::CurrentLine)
        )?;

        if vis_idx == cursor_pos {
            queue!(out, style::SetAttribute(style::Attribute::Reverse))?;
        }

        // Indentation large par niveau
        for _ in 0..e.depth {
            queue!(out, style::Print("    "))?; // 4 espaces par niveau
        }

        // Sélection [ ] ou [1], [2]... ou [⭐] si favori
        let sel_label = if let Some(idx) = e.sel_index {
            format!("[{}]", idx + 1)
        } else if e.is_favorite && e.root_type.is_none() {
            "[⭐]".to_string()
        } else {
            "[ ]".to_string()
        };
        queue!(out, style::Print(sel_label))?;
        queue!(out, style::Print(" "))?;

        if e.is_dir {
            let marker = if e.expanded { "▾" } else { "▸" };
            let emoji = get_file_emoji(&e.path);
            queue!(
                out,
                style::SetForegroundColor(style::Color::Blue),
                style::SetAttribute(style::Attribute::Bold),
                style::Print(format!("{} {} {}", marker, emoji, e.name)),
                style::ResetColor,
                style::SetAttribute(style::Attribute::Reset),
            )?;
        } else {
            let emoji = get_file_emoji(&e.path);
            queue!(
                out,
                style::SetForegroundColor(style::Color::White),
                style::Print(format!("  {} {}", emoji, e.name)),
                style::ResetColor,
            )?;
        }

        if vis_idx == cursor_pos {
            queue!(out, style::SetAttribute(style::Attribute::Reset))?;
        }
    }

    out.flush()?;
    Ok(())
}

/// Ouvre un fichier avec l'app par défaut (optionnel, si tu veux l'utiliser sur une touche 'o')
fn open_with_default_app(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(path)
            .spawn()
            .context("Failed to spawn 'open'")?;
    }

    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(path)
            .spawn()
            .context("Failed to spawn 'xdg-open'")?;
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .arg("/C")
            .arg("start")
            .arg("")
            .arg(path)
            .spawn()
            .context("Failed to spawn 'start'")?;
    }

    Ok(())
}

/// Quote pour que $(xp) marche à peu près correctement en shell POSIX
fn shell_escape(path: &Path) -> String {
    let s = path.to_string_lossy();
    // Si pas de caractères "douteux", on renvoie brut
    if s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
    {
        return s.to_string();
    }

    // Sinon on met entre quotes simples, en échappant les quotes simples
    let mut escaped = String::from("'");
    for ch in s.chars() {
        if ch == '\'' {
            escaped.push_str("'\\''");
        } else {
            escaped.push(ch);
        }
    }
    escaped.push('\'');
    escaped
}

fn main() -> Result<()> {
    // Ne plus accepter d'arguments, utiliser toujours le répertoire courant
    let root = env::current_dir()
        .context("Failed to get current directory")?;

    if !root.exists() || !root.is_dir() {
        bail!("Current directory does not exist or is not a directory");
    }

    let mut favorites = load_favorites();
    let mut entries = build_full_tree(&root, &favorites)?;

    enable_raw_mode()?;
    let mut term = stderr();
    execute!(term, terminal::EnterAlternateScreen, cursor::Hide)?;

    let mut cursor_pos: usize = 0;
    let mut scroll_offset: usize = 0;
    let mut selection_order: Vec<usize> = Vec::new();

    let mut visible = build_visible_indices(&entries);
    render(&entries, &visible, cursor_pos, scroll_offset, &root)?;

    // Boucle principale
    loop {
        match read()? {
            Event::Key(k) => {
                let (_, term_height) = terminal::size().unwrap_or((80, 24));
                let available_height =
                    (term_height as usize).saturating_sub(HEADER_ROWS as usize).max(1);

                // Calculer les seuils pour le scroll anticipé
                let scroll_threshold_top = available_height / 3;
                let scroll_threshold_bottom = (available_height * 2) / 3;

                visible = build_visible_indices(&entries);
                if visible.is_empty() {
                    cursor_pos = 0;
                    scroll_offset = 0;
                    continue;
                }
                if cursor_pos >= visible.len() {
                    cursor_pos = visible.len().saturating_sub(1);
                }

                let mut jump_to_idx: Option<usize> = None;

                match k.code {
                    KeyCode::Char('q') => {
                        // Quitter sans rien renvoyer
                        break;
                    }
                    KeyCode::Up => {
                        if cursor_pos > 0 {
                            cursor_pos -= 1;
                            
                            // Position relative du curseur dans la fenêtre visible
                            let cursor_relative = cursor_pos.saturating_sub(scroll_offset);
                            
                            // Scroll anticipé vers le haut (quand on est dans le premier tiers)
                            if cursor_relative < scroll_threshold_top && scroll_offset > 0 {
                                scroll_offset = scroll_offset.saturating_sub(1);
                            }
                        }
                    }
                    KeyCode::Down => {
                        if cursor_pos + 1 < visible.len() {
                            cursor_pos += 1;
                            
                            // Position relative du curseur dans la fenêtre visible
                            let cursor_relative = cursor_pos.saturating_sub(scroll_offset);
                            
                            // Scroll anticipé vers le bas (quand on dépasse les 2/3)
                            if cursor_relative > scroll_threshold_bottom {
                                let max_scroll = visible.len().saturating_sub(available_height);
                                if scroll_offset < max_scroll {
                                    scroll_offset += 1;
                                }
                            }
                        }
                    }
                    KeyCode::Right => {
                        let idx = visible[cursor_pos];
                        if entries[idx].is_dir && !entries[idx].expanded {
                            // Charger et expand à la demande
                            let _ = expand_dir(&mut entries, idx, &favorites);
                        }
                    }
                    KeyCode::Left => {
                        let idx = visible[cursor_pos];
                        if entries[idx].is_dir && entries[idx].expanded {
                            // replie et reset les enfants
                            collapse_dir(&mut entries, idx);
                        } else {
                            // Aller au parent si possible
                            let depth = entries[idx].depth;
                            if depth > 0 {
                                let mut p = idx;
                                while p > 0 {
                                    p -= 1;
                                    if entries[p].depth < depth {
                                        jump_to_idx = Some(p);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    KeyCode::Char(' ') => {
                        // Toggle sélection
                        let idx = visible[cursor_pos];

                        if let Some(pos) = selection_order.iter().position(|&v| v == idx) {
                            // déjà sélectionné -> on retire
                            selection_order.remove(pos);
                        } else {
                            // nouveau -> on ajoute
                            selection_order.push(idx);
                        }

                        recompute_selection_indices(&mut entries, &selection_order);
                    }
                    KeyCode::Char('o') => {
                        // Optionnel : ouvrir le fichier/dossier sélectionné dans le système
                        let idx = visible[cursor_pos];
                        let e = &entries[idx];
                        if !e.is_dir {
                            let _ = open_with_default_app(&e.path);
                        }
                    }
                    KeyCode::Char('f') => {
                        // Toggle favori
                        let idx = visible[cursor_pos];
                        let e = &entries[idx];
                        
                        if e.root_type.is_none() && e.is_dir {
                            let path = e.path.clone();
                            
                            if e.is_favorite {
                                favorites.retain(|p| p != &path);
                                entries[idx].is_favorite = false;
                            } else {
                                if !favorites.contains(&path) {
                                    favorites.push(path.clone());
                                }
                                entries[idx].is_favorite = true;
                            }
                            
                            let _ = save_favorites(&favorites);
                            // Reconstruire l'arbre
                            entries = build_full_tree(&root, &favorites)?;
                            recompute_selection_indices(&mut entries, &selection_order);
                        }
                    }
                    KeyCode::Enter => {
                        // Valider et quitter
                        break;
                    }
                    _ => {}
                }

                // Après modification, on recalcule les visibles et position de curseur/scroll
                visible = build_visible_indices(&entries);

                if visible.is_empty() {
                    cursor_pos = 0;
                    scroll_offset = 0;
                } else {
                    if let Some(target_idx) = jump_to_idx {
                        if let Some(new_row) = visible.iter().position(|&i| i == target_idx) {
                            cursor_pos = new_row;
                            
                            // Ajuster le scroll pour centrer approximativement le curseur
                            let cursor_relative = cursor_pos.saturating_sub(scroll_offset);
                            if cursor_relative < scroll_threshold_top {
                                scroll_offset = cursor_pos.saturating_sub(scroll_threshold_top);
                            } else if cursor_relative > scroll_threshold_bottom {
                                scroll_offset = cursor_pos.saturating_sub(scroll_threshold_bottom);
                            }
                        }
                    }

                    if cursor_pos >= visible.len() {
                        cursor_pos = visible.len().saturating_sub(1);
                    }

                    let max_scroll = visible.len().saturating_sub(available_height);
                    scroll_offset = scroll_offset.min(max_scroll);
                }

                render(&entries, &visible, cursor_pos, scroll_offset, &root)?;
            }
            Event::Resize(_, _) => {
                visible = build_visible_indices(&entries);
                render(&entries, &visible, cursor_pos, scroll_offset, &root)?;
            }
            _ => {}
        }
    }

    let mut term = stderr();
    execute!(term, cursor::Show, terminal::LeaveAlternateScreen)?;
    disable_raw_mode()?;

    // Construction de la liste finale à renvoyer sur stdout
    let visible = build_visible_indices(&entries); // au cas où
    let mut final_paths: Vec<PathBuf> = Vec::new();

    if !selection_order.is_empty() {
        for &idx in &selection_order {
            if idx < entries.len() {
                final_paths.push(entries[idx].path.clone());
            }
        }
    } else if !visible.is_empty() {
        // aucune sélection => on prend la ligne courante
        let idx = visible
            .get(cursor_pos)
            .copied()
            .unwrap_or(visible[visible.len() - 1]);
        final_paths.push(entries[idx].path.clone());
    }

    if !final_paths.is_empty() {
        // On renvoie une seule ligne, avec les chemins séparés par des espaces, chacun shell-escapé
        let joined = final_paths
            .iter()
            .map(|p| shell_escape(p))
            .collect::<Vec<_>>()
            .join(" ");
        println!("{}", joined);
    }

    Ok(())
}
