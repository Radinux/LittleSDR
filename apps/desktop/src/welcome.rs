//! The first launch: what the system lacks and the command that installs it (for this
//! distribution), the udev rules for RTL-SDR dongles, adding LittleSDR to the applications
//! menu, the receiver and the locator. Shown once (again with --welcome).

use crate::{pill, App, AMBER, DIM, ON_CONTAINER, PRIMARY_CONTAINER, SURFACE, SURFACE_HIGH};
use eframe::egui::{self, Color32, RichText, Vec2};

static DESKTOP: &str = include_str!("../../../packaging/linux/io.github.Radinux.LittleSDR.desktop");
static ICON: &[u8] = include_bytes!("../../../packaging/linux/io.github.Radinux.LittleSDR.svg");
const ID: &str = "io.github.Radinux.LittleSDR";

/// A library the engine loads when it needs it: file, what it is for, needed or a plus, and
/// its package for pacman, apt, dnf, zypper
struct Lib {
    file: &'static str,
    what: &'static str,
    needed: bool,
    pkg: [&'static str; 4],
}

const LIBS: [Lib; 7] = [
    Lib { file: "librtlsdr.so", what: "clés RTL-SDR en USB", needed: true, pkg: ["rtl-sdr", "rtl-sdr", "rtl-sdr", "rtl-sdr"] },
    Lib { file: "libfaad.so", what: "son du DAB+ et du DRM", needed: true, pkg: ["faad2", "libfaad2", "faad2-libs", "libfaad2"] },
    Lib { file: "libairspy.so", what: "récepteurs Airspy R2 / Mini", needed: false, pkg: ["airspy", "airspy", "airspyone_host", "airspy"] },
    Lib { file: "libairspyhf.so", what: "récepteur Airspy HF+", needed: false, pkg: ["airspyhf", "airspyhf", "airspyhf", "airspyhf"] },
    Lib { file: "libhackrf.so", what: "récepteur HackRF One", needed: false, pkg: ["hackrf", "hackrf", "hackrf", "hackrf"] },
    Lib { file: "libSoapySDR.so", what: "récepteurs SoapySDR (LimeSDR, USRP…)", needed: false, pkg: ["soapysdr", "soapysdr-tools", "SoapySDR", "soapy-sdr"] },
    Lib { file: "libcodec2.so", what: "voix numérique M17", needed: false, pkg: ["codec2", "codec2", "codec2", "codec2"] },
];

/// The package manager of this distribution: (index in Lib::pkg, install command)
fn distro() -> Option<(usize, &'static str)> {
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default().to_lowercase();
    let id = |k: &str| os.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").trim_matches('"').to_string();
    let ids = format!("{} {}", id("id="), id("id_like="));
    let has = |w: &str| ids.split_whitespace().any(|x| x == w);
    if has("arch") {
        Some((0, "sudo pacman -S --needed"))
    } else if has("debian") || has("ubuntu") {
        Some((1, "sudo apt install"))
    } else if has("fedora") || has("rhel") {
        Some((2, "sudo dnf install"))
    } else if has("suse") || has("opensuse") {
        Some((3, "sudo zypper install"))
    } else {
        None
    }
}

/// The libraries the dynamic linker knows (read once)
fn known_libs() -> String {
    std::process::Command::new("ldconfig").arg("-p").output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default()
}

/// udev rules that let a user open RTL-SDR dongles (vendor 0bda, product 2838)
fn rtl_udev_rules() -> bool {
    ["/etc/udev/rules.d", "/usr/lib/udev/rules.d", "/lib/udev/rules.d"].iter().any(|d| {
        std::fs::read_dir(d).into_iter().flatten().flatten().any(|e| {
            std::fs::read_to_string(e.path()).map(|t| {
                let t = t.to_lowercase();
                t.contains("0bda") && t.contains("2838")
            }).unwrap_or(false)
        })
    })
}

pub struct Welcome {
    flatpak: bool,
    /// (lib, present)
    libs: Vec<(usize, bool)>,
    udev: bool,
    distro: Option<(usize, &'static str)>,
    installed: bool,
    note: Option<String>,
}

impl Welcome {
    pub fn new() -> Welcome {
        let flatpak = std::env::var_os("FLATPAK_ID").is_some();
        let known = known_libs();
        // The Flatpak carries librtlsdr and libfaad
        let libs = (0..LIBS.len()).map(|i| (i, flatpak && i <= 1 || known.contains(LIBS[i].file))).collect();
        let exe = std::env::current_exe().ok().map(|p| p.display().to_string()).unwrap_or_default();
        let home = std::env::var("HOME").unwrap_or_default();
        let installed = flatpak || exe.starts_with("/usr/") || exe.starts_with(&format!("{home}/.local/bin")) || std::path::Path::new(&format!("{home}/.local/share/applications/{ID}.desktop")).exists();
        Welcome { flatpak, libs, udev: rtl_udev_rules(), distro: distro(), installed, note: None }
    }

    /// The command that installs what is missing (the udev rules come with rtl-sdr)
    fn command(&self, with_optional: bool) -> Option<String> {
        let (k, cmd) = self.distro?;
        let mut pkgs: Vec<&str> = self.libs.iter().filter(|(i, ok)| !ok && (with_optional || LIBS[*i].needed)).map(|(i, _)| LIBS[*i].pkg[k]).collect();
        // The udev rules come with the rtl-sdr package (once in the list)
        if !self.udev && !self.flatpak && !pkgs.contains(&"rtl-sdr") {
            pkgs.insert(0, "rtl-sdr");
        }
        (!pkgs.is_empty()).then(|| format!("{cmd} {}", pkgs.join(" ")))
    }

    /// Copies this program, the menu entry and the icon into the user's folders
    fn install(&mut self) {
        let home = std::env::var("HOME").unwrap_or_default();
        let r = (|| -> std::io::Result<()> {
            let bin = format!("{home}/.local/bin");
            let apps = format!("{home}/.local/share/applications");
            let icons = format!("{home}/.local/share/icons/hicolor/scalable/apps");
            for d in [&bin, &apps, &icons] {
                std::fs::create_dir_all(d)?;
            }
            let dest = format!("{bin}/littlesdr-desktop");
            std::fs::copy(std::env::current_exe()?, &dest)?;
            let desktop: String = DESKTOP.lines().map(|l| if l.starts_with("Exec=") { format!("Exec={dest}") } else { l.to_string() }).collect::<Vec<_>>().join("\n");
            std::fs::write(format!("{apps}/{ID}.desktop"), desktop + "\n")?;
            std::fs::write(format!("{icons}/{ID}.svg"), ICON)?;
            Ok(())
        })();
        match r {
            Ok(()) => {
                self.installed = true;
                self.note = Some("Ajouté : LittleSDR est dans le menu des applications.".into());
            }
            Err(e) => self.note = Some(format!("Impossible d'installer : {e}")),
        }
    }
}

impl App {
    /// The welcome card over the window, until "C'est parti"
    pub(crate) fn welcome_screen(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.welcome.take() else { return };
        let mut done = false;
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("welcome_dim")).order(egui::Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(170));
            ui.allocate_space(screen.size());
        });
        egui::Window::new("welcome")
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .min_width(680.0_f32.min(screen.width() - 60.0))
            .max_width(680.0_f32.min(screen.width() - 60.0))
            .frame(egui::Frame::default().fill(SURFACE).corner_radius(24.0).inner_margin(28.0))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().max_height(screen.height() - 120.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.label(RichText::new("Bienvenue dans LittleSDR").size(28.0).strong());
                    ui.label(RichText::new("Quelques vérifications, et c'est parti.").color(DIM));
                    ui.add_space(14.0);

                    // What the system lacks, and the command for it
                    ui.label(RichText::new("Ce qu'il faut sur le système").strong().color(AMBER));
                    let row = |ui: &mut egui::Ui, ok: bool, name: &str, what: &str, needed: bool| {
                        ui.horizontal(|ui| {
                            let (mark, col) = if ok { ("✔", Color32::from_rgb(120, 200, 120)) } else if needed { ("✘", Color32::from_rgb(240, 110, 100)) } else { ("–", DIM) };
                            ui.label(RichText::new(mark).color(col).strong());
                            ui.label(RichText::new(name).monospace());
                            ui.label(RichText::new(if ok { what.to_string() } else if needed { format!("{what} : manquant") } else { format!("{what} : absent (en option)") }).color(DIM));
                        });
                    };
                    ui.scope(|ui| {
                        // A tight list
                        ui.spacing_mut().interact_size.y = 20.0;
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if !w.flatpak {
                            row(ui, w.udev, "règles udev RTL-SDR", "clé RTL-SDR sans être root", true);
                        }
                        for (i, ok) in w.libs.clone() {
                            row(ui, ok, LIBS[i].file, LIBS[i].what, LIBS[i].needed);
                        }
                    });
                    let needed = w.command(false);
                    let all = w.command(true);
                    match (&w.distro, &all) {
                        (_, None) => {
                            ui.label(RichText::new("Tout est là.").color(Color32::from_rgb(120, 200, 120)));
                        }
                        (None, Some(_)) => {
                            ui.label(RichText::new("Installe les paquets correspondants avec le gestionnaire de paquets de ta distribution.").color(DIM));
                        }
                        (Some(_), Some(all)) => {
                            ui.add_space(4.0);
                            for (label, cmd) in [("L'essentiel", needed.clone()), ("Avec tous les récepteurs", (needed.as_deref() != Some(all.as_str())).then(|| all.clone()))] {
                                let Some(cmd) = cmd else { continue };
                                ui.label(RichText::new(label).color(DIM));
                                ui.horizontal(|ui| {
                                    egui::Frame::default().fill(SURFACE_HIGH).corner_radius(10.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                                        ui.label(RichText::new(&cmd).monospace());
                                    });
                                    if ui.button("Copier").on_hover_text("À coller dans un terminal").clicked() {
                                        ui.ctx().copy_text(cmd.clone());
                                        w.note = Some("Commande copiée : colle-la dans un terminal, puis relance LittleSDR.".into());
                                    }
                                });
                            }
                        }
                    }
                    if !w.udev && !w.flatpak {
                        ui.label(RichText::new("Après l'installation des règles udev, débranche et rebranche la clé.").color(DIM));
                    }
                    if w.flatpak {
                        ui.label(RichText::new("Version Flatpak : les bibliothèques sont fournies. Pour une clé RTL-SDR sans être root, il faut les règles udev du paquet rtl-sdr sur le système.").color(DIM));
                    }

                    // The applications menu
                    if !w.installed {
                        ui.add_space(14.0);
                        ui.label(RichText::new("Menu des applications").strong().color(AMBER));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("LittleSDR est lancé depuis ce dossier.").color(DIM));
                            if ui.button("Ajouter au menu").clicked() {
                                w.install();
                            }
                        });
                    }

                    // Receiver and locator
                    ui.add_space(14.0);
                    ui.label(RichText::new("Ton récepteur").strong().color(AMBER));
                    let current = self.svc.selected_source();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        for name in self.svc.source_names() {
                            if pill(ui, name == current, &name).clicked() {
                                self.svc.select_source(&name);
                                self.refresh_menu(None);
                            }
                        }
                    });
                    ui.label(RichText::new("Ses réglages (adresse d'un serveur…) sont dans l'onglet Récepteur.").color(DIM));
                    ui.add_space(8.0);
                    self.locator_field(ui);

                    if let Some(n) = &w.note {
                        ui.add_space(8.0);
                        ui.label(RichText::new(n).color(AMBER));
                    }
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        let go = egui::Button::new(RichText::new("C'est parti").size(18.0).strong().color(ON_CONTAINER)).fill(PRIMARY_CONTAINER).corner_radius(20.0).min_size(Vec2::new(160.0, 44.0));
                        if ui.add(go).clicked() {
                            done = true;
                        }
                        ui.label(RichText::new("Cet écran revient avec littlesdr-desktop --welcome").color(DIM));
                    });
                });
            });
        if done {
            let _ = std::fs::create_dir_all(&self.root);
            let _ = std::fs::write(format!("{}/desktop_welcome", self.root), "1");
        } else {
            self.welcome = Some(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(missing: &[usize], udev: bool, distro: usize, cmd: &'static str) -> Welcome {
        Welcome { flatpak: false, libs: (0..LIBS.len()).map(|i| (i, !missing.contains(&i))).collect(), udev, distro: Some((distro, cmd)), installed: true, note: None }
    }

    #[test]
    fn rtlsdr_once() {
        // librtlsdr and the udev rules missing: one rtl-sdr package
        let w = with(&[0], false, 0, "sudo pacman -S --needed");
        assert_eq!(w.command(false).as_deref(), Some("sudo pacman -S --needed rtl-sdr"));
    }

    #[test]
    fn commands_for_what_is_missing() {
        // faad2 and HackRF missing, no udev rules, on Arch
        let w = with(&[1, 4], false, 0, "sudo pacman -S --needed");
        assert_eq!(w.command(false).as_deref(), Some("sudo pacman -S --needed rtl-sdr faad2"));
        assert_eq!(w.command(true).as_deref(), Some("sudo pacman -S --needed rtl-sdr faad2 hackrf"));
        // Only an option missing, on Debian: nothing essential
        let w = with(&[6], true, 1, "sudo apt install");
        assert_eq!(w.command(false), None);
        assert_eq!(w.command(true).as_deref(), Some("sudo apt install codec2"));
        // Everything there
        assert_eq!(with(&[], true, 2, "sudo dnf install").command(true), None);
    }
}

