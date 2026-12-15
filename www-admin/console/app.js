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
  './modules/gallery.js',
  './modules/quizbuilder.js',
  './modules/quizvers.js',
  './modules/rewards.js',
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
  './modules/settings.js',
  './modules/hosting.js',
  './modules/content.js',
  './modules/support.js',
  './modules/impersonation.js',
  './modules/ops.js',
  './modules/profile.js',
  './modules/libraries.js'
];

/* Cloudflare stores these modules at the edge for 4 h (measured 2026-12-07: the served
 * /console/modules/quizbuilder.min.js answered cf-cache-status HIT, age 2993 s, while this origin
 * already held the fixed bytes — so a published module fix stayed invisible after deploy). A
 * version suffix makes every module a NEW cache key, which the edge has to fetch from this origin.
 * Bump CACHE_BUST on every console publish; it costs one cold fetch per module, once.
 * (kanban t_6a859a59) */
const CACHE_BUST = '?v=20261215b';

for (const m of MODULES) {
  try {
    await import(m + CACHE_BUST);
  } catch (e) {
    console.error('[console] module failed to load: ' + m, e);
  }
}

boot();
