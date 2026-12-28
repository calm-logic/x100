import { registerRootComponent } from 'expo';

import App from './App';
import { defineLook } from './src/notify/background';

defineLook();
registerRootComponent(App);
