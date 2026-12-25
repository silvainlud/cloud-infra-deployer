import { useEffect, useState } from "react";

export type ThemeChoice = "light" | "dark" | "system";
const KEY = "deployer-theme";

export function storedChoice(): ThemeChoice {
  try {
    const v = localStorage.getItem(KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}

const mq = () => window.matchMedia("(prefers-color-scheme: dark)");

export function resolve(choice: ThemeChoice): "light" | "dark" {
  return choice === "system" ? (mq().matches ? "dark" : "light") : choice;
}

export function applyTheme(choice: ThemeChoice) {
  const t = resolve(choice);
  document.documentElement.setAttribute("data-theme", t);
  document.documentElement.style.colorScheme = t;
}

/** Choix de l'utilisateur (mémorisé) et thème effectif ; en mode « système », suit prefers-color-scheme. */
export function useTheme() {
  const [choice, setChoice] = useState<ThemeChoice>(storedChoice);
  const [effective, setEffective] = useState<"light" | "dark">(() => resolve(storedChoice()));
  useEffect(() => {
    applyTheme(choice);
    setEffective(resolve(choice));
    if (choice !== "system") return;
    const m = mq();
    const on = () => { applyTheme("system"); setEffective(resolve("system")); };
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, [choice]);
  const set = (c: ThemeChoice) => {
    try { if (c === "system") localStorage.removeItem(KEY); else localStorage.setItem(KEY, c); } catch { /* stockage indisponible */ }
    window.dispatchEvent(new Event("deployer-theme"));
    setChoice(c);
  };
  // Plusieurs composants (barre + diagramme) lisent le thème : on se resynchronise sur l'événement.
  useEffect(() => {
    const h = () => setChoice(storedChoice());
    window.addEventListener("deployer-theme", h);
    return () => window.removeEventListener("deployer-theme", h);
  }, []);
  return { choice, effective, set };
}
