export const THEME_KEY = "shadow-theme";

/** Script for <head>: apply the saved theme before first paint. Light unless the user picked dark. */
export const themeInitScript = `try{document.documentElement.dataset.theme=localStorage.getItem("${THEME_KEY}")==="dark"?"dark":"light"}catch(e){document.documentElement.dataset.theme="light"}`;
