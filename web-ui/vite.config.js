import { defineConfig, runnerImport } from "vite";
import { nonaniumUi } from "@nonanium/ui/vite";

const target = "http://127.0.0.1:1985";
const themeId = "tensamin";
const themeModule = "virtual:nonanium-theme.css";

// The library's ThemeProvider injects a <style> element, which the admin CSP blocks, so render the shipped theme at build time.
function nonaniumTheme() {
  let theme;
  let css;

  return {
    name: "nonanium-theme",
    async configResolved(config) {
      const { module } = await runnerImport("@nonanium/ui/node", {
        root: config.root,
        logLevel: "error",
      });
      theme = module.findTheme(module.BUILT_IN_THEMES, themeId);
      css = [
        module.renderThemeCss(theme),
        `:root[data-theme="${theme.id}"] { --ui-font-scale: ${theme.design.fontScale}; }`,
        theme.customCss,
      ].join("\n\n");
    },
    resolveId(id) {
      if (id === themeModule) return `\0${id}`;
    },
    load(id) {
      if (id === `\0${themeModule}`) return css;
    },
    transformIndexHtml(html) {
      return html.replace(
        "<html",
        `<html data-theme="${theme.id}" data-font="${theme.design.fontFamily}" data-mono-font="${theme.design.monoFontFamily}"`,
      );
    },
  };
}

export default defineConfig({
  plugins: [nonaniumUi({ defaultThemeId: themeId }), nonaniumTheme()],
  build: { assetsInlineLimit: 0 },
  server: {
    proxy: {
      "/api": {
        target,
        changeOrigin: true,
        configure(proxy) {
          proxy.on("proxyReq", (request, incoming) => {
            if (incoming.headers.origin === `http://${incoming.headers.host}`) {
              request.setHeader("Origin", target);
            }
          });
        },
      },
    },
  },
});
