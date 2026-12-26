# Third-party notices — ImpKeeper UI workspace

Bundled runtime dependencies and the build tools whose helper code ends up in the bundle, pinned in `package.json` / `package-lock.json`. Font and icon licence texts and the shared React/React DOM/scheduler MIT text are copied under `ui/licenses/` (`geist-OFL-1.1.txt`, `geist-mono-OFL-1.1.txt`, `phosphor-icons-MIT.txt`, `react-MIT.txt`); the Vite and Rolldown texts are `vite-MIT.txt` and `rolldown-MIT.txt`.

| Package                           | Version | Licence | Upstream                                                      | Use                                    |
| --------------------------------- | ------- | ------- | ------------------------------------------------------------- | -------------------------------------- |
| `@fontsource-variable/geist`      | 5.3.1   | OFL-1.1 | https://github.com/fontsource/font-files (Geist, Vercel)      | Bundled UI font                        |
| `@fontsource-variable/geist-mono` | 5.3.1   | OFL-1.1 | https://github.com/fontsource/font-files (Geist Mono, Vercel) | Bundled code font                      |
| `@phosphor-icons/web`             | 2.1.2   | MIT     | https://github.com/phosphor-icons/web                         | Bundled icon font/CSS (regular weight) |
| `react`                           | 19.3.1  | MIT     | https://github.com/facebook/react                             | UI runtime                             |
| `react-dom`                       | 19.3.1  | MIT     | https://github.com/facebook/react                             | Browser renderer                       |
| `scheduler`                       | 0.28.0  | MIT     | https://github.com/facebook/react                             | Dependency of React DOM                |
| `vite`                            | 8.4.4   | MIT     | https://github.com/vitejs/vite                                | Module preload helper in the bundle    |
| `rolldown`                        | 1.5.1   | MIT     | https://github.com/rolldown/rolldown                          | Module interop helper in the bundle    |

Build/test tooling (not shipped in the bundle apart from the helpers above): TypeScript 7.0.2 (Apache-2.0), Vitest 5.1.2 (MIT), jsdom 31.3.0 (MIT), Testing Library 16.3.3 (MIT), Playwright 1.66.1 (Apache-2.0), `@axe-core/playwright` 4.14.1 (MPL-2.0), Prettier 3.10.3 (MIT), oxlint 1.98.0 (MIT), `@vitejs/plugin-react` 6.3.1 (MIT). No external runtime requests are made; fonts and icons are bundled locally.
