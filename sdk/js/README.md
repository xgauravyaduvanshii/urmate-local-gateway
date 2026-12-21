# urmate Local Gateway — JS SDK

```js
import { GatewayClient } from './src/index.js';
const gw = new GatewayClient();
console.log(await gw.models());
const res = await gw.chat({ model:'openai/gpt-4o-mini', messages:[{role:'user',content:'Hello'}] });
```
MIT © Gaurav Kumar Yadav · https://urmate.tech
