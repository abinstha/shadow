export const THEME_KEY = "shadow-theme";

/** Script for <head>: apply the saved theme before first paint. */
export const themeInitScript = `try{var t=localStorage.getItem("${THEME_KEY}");if(t==="light"||t==="dark")document.documentElement.dataset.theme=t}catch(e){}`;
