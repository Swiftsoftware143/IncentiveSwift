/* IncentiveSwift admin console — module manifest.
 *
 * core first (it defines the registry), then one import per feature module (each registers its
 * own screens), then boot. Adding a feature = one import here + one file in ./modules/.
 */
import { boot } from './core.js';
import './modules/dashboard.js';
import './modules/campaigns.js';
import './modules/rewards.js';
import './modules/loyalty.js';
import './modules/plans.js';
import './modules/workspaces.js';
import './modules/accounts.js';
import './modules/integrations.js';
import './modules/settings.js';
import './modules/content.js';
import './modules/support.js';
import './modules/impersonation.js';
import './modules/ops.js';
import './modules/profile.js';

boot();
