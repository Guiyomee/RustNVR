import './index.css'
import { loadLanguage } from './lib/i18n'

// The language first: texts defined outside components (menus, lists) are
// written when their module loads, so the rest of the interface is imported
// only once it is known.
void loadLanguage().finally(() => import('./boot'))
