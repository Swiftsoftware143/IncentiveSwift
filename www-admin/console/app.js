/* IncentiveSwift admin console — module manifest.
 *
 * core first (it defines the registry), then one import per feature module (each registers its
 * own screens), then boot. Adding a feature = one import here + one file in ./modules/.
 */
import { boot } from './core.js';

/* The imports are DYNAMIC on purpose (kanban t_3d428153, acceptance 3): a module file is one
 * feature, so deleting it must remove exactly that feature. A static `import` graph fails as a
 * whole — one missing file and the console renders nothing — which is not a split, it is one file
 * with extra steps. Each import is isolated: a module that fails to load loses its own nav lines
 * and screens, logs one line, and the rest of the console still boots.
 * Adding a feature = one file in ./modules/ + one line here. */
const MODULES = [
  './modules/dashboard.js',
  './modules/campaigns.js',
  './modules/rules.js',
  './modules/milestones.js',
  './modules/gallery.js',
  './modules/quizbuilder.js',
  './modules/quizvers.js',
  './modules/rewards.js',
  './modules/award.js',
  './modules/loyalty.js',
  './modules/kiosk.js',
  './modules/referral-ladder.js',
  './modules/referral-fraud.js',
  './modules/growth.js',
  './modules/referral-credits.js',
  './modules/badges.js',
  './modules/vip-tiers.js',
  './modules/plans.js',
  './modules/workspaces.js',
  './modules/accounts.js',
  './modules/integrations.js',
  './modules/texting.js',
  './modules/sms-numbers.js',
  './modules/settings.js',
  './modules/hosting.js',
  './modules/content.js',
  './modules/support.js',
  './modules/support-chat.js',
  './modules/impersonation.js',
  './modules/ops.js',
  './modules/profile.js',
  './modules/libraries.js',
  './modules/consent.js'
];

/* DO NOT append a cache-bust query to these specifiers (kanban t_2af593d1).
 *
 * A `?v=…` suffix on the dynamic import makes the ENTRY module a different URL from the same
 * module reached through a sibling's relative import (`./modules/dashboard.js?v=…` vs the plain
 * `./accounts.js` that dashboard.js imports). The browser then evaluates that file TWICE, and each
 * instance calls register(), so every nav id it owns is declared twice and the console fails its
 * own boot check (measured live 2026-12-17: `[console] DUPLICATE NAV ID(s): campaigns, my-plan,
 * plans, plan-tiers, tags, leads, contacts, reviews, calendar, call-logs, deals, impersonation,
 * ops`).
 *
 * The query suffix is not needed for freshness anyway: the admin console is served with
 * `Cache-Control: no-store` and Cloudflare answers `cf-cache-status: BYPASS` on BOTH mounts
 * (`admin.incentiveswift.com/admin/console/...` and `app.incentiveswift.com/admin/console/...`,
 * measured 2026-12-17), so every publish is fetched fresh without versioning the URL.
 * One canonical URL per module = one instance per module. */
for (const m of MODULES) {
  try {
    await import(m);
  } catch (e) {
    console.error('[console] module failed to load: ' + m, e);
  }
}

boot();
