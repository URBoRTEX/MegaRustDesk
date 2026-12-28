// Synthetic browser fixture: translated Sciter layout, not native Sciter or a real login.
const fs = require('fs');
const path = require('path');
const assert = require('node:assert/strict');
const { chromium } = require('playwright');
const root = path.resolve(__dirname, '../..');
const read = p => fs.readFileSync(path.join(root, p), 'utf8');
const tis = read('src/ui/index.tis');
const component = tis.split('class AgentPublicLogin: Reactor.Component {')[1].split('\nclass AgentUpdates:')[0];
assert(component, 'AgentPublicLogin source missing');
const logic = component.match(/var pending = state[\s\S]*?(?=\s*return <div #public-login>)/)[0];
const body = component.match(/return <div #public-login>([\s\S]*?)<\/div>;\s*\}/)[1];
const label = id => {
  const match = body.match(new RegExp(`<button \\.button \\.outline #public-${id}>([^<]+)</button>`));
  assert(match, `missing ${id} button`);
  return match[1];
};
const events = [...component.matchAll(/event click \$\(button#public-([\w-]+)\) \{ handler\.(\w+)\(([^)]*)\); \}/g)]
  .map(([,id,method,arg]) => ({id,method,arg:arg ? JSON.parse(arg) : null}));
assert.equal(events.length, 5);
// The browser renderer below mirrors these TIS branches; fail if that contract changes.
for (const branch of ['if (state == "private")', 'pending ? <button', 'state == "signing_out" ? ""', 'state == "signed_in" || state == "logout_failed"'])
  assert(component.includes(branch), `TIS branch changed: ${branch}`);
assert(!component.includes('verification_code') && !component.includes('#public-verify'), 'additional code UI must be absent');
const privateLogin = tis.split('function login() {')[1].split('function logout()')[0];
assert(privateLogin.includes('handler.agent_login_status() != "private"') && privateLogin.includes('msgbox("custom-login"'));
const desktopLogic = tis.slice(tis.indexOf('function agentDesktopAvailability()'), tis.indexOf('class ShareRdp:'));
const idLogic = tis.slice(tis.indexOf('var reg = '), tis.indexOf('event keydown (evt)'));
const desktopComponent = tis.split('class AgentDesktop: Reactor.Component {')[1].split('class App:')[0];
const desktopLabel = desktopComponent.match(/<button \.button \.outline #agent-desktop-open>([^<]+)<\/button>/)[1];
const desktopClick = desktopComponent.split('event click $(button#agent-desktop-open) {')[1].split('}')[0];
assert(desktopComponent.includes('if (!agentDesktopAvailability())') && desktopComponent.includes('style="display:none"'));
assert(tis.includes('if (isEnterKey(evt))') && tis.includes('var el = $(button#connect);') && tis.includes('el.sendEvent("click")'));
const css = (read('src/ui/common.css') + read('src/ui/index.css'))
  .replace(/var\(([\w-]+)\)\s*:/g, '--$1:').replace(/color\(([\w-]+)\)/g, 'var(--$1)')
  .replace(/flow:\s*horizontal/g, 'display:flex;flex-direction:row').replace(/flow:\s*vertical/g, 'display:flex;flex-direction:column')
  .replace(/border-spacing:/g, 'gap:').replace(/width:\s*\*/g, 'width:100%').replace(/height:\s*\*/g, 'height:100%')
  .replace(/size:\s*\*/g, 'flex:1').replace(/overflow:\s*scroll-indicator/g, 'overflow:auto')
  .replace('@CARD;', 'padding:1.6em;gap:1em;background:var(--bg);border-radius:1em;');
// Flex and box sizing below translate Sciter's flow/length semantics for Chromium.
const bridgeCss = `html,body{height:100%}body{font:16px system-ui}.app{height:100%}.left-pane{flex:none;box-sizing:border-box}.right-pane{min-width:0;display:flex}.right-content{box-sizing:border-box;min-width:0;align-items:flex-start}.card-connect{display:flex;flex-direction:column;box-sizing:content-box}#remote_id{box-sizing:border-box;min-width:0}#public-login{display:flex;flex-direction:column}#public-providers>button{flex:1;min-width:0;box-sizing:border-box}.right-buttons{white-space:nowrap}`;
const markup = `<div class="app"><div class="left-pane"><div><div class="title">Разрешить доступ к этому компьютеру</div><div class="lighter-text">Ваш рабочий стол</div><div class="your-desktop"><div>ID</div><input type="text" readonly value="123 456 789"></div></div><div class="agent-updates"><div class="lighter-text">MegaRustDesk</div><button class="button outline">Проверить обновления</button></div></div><div class="right-pane"><div class="right-content"><div class="card-connect"><div class="title">Управлять другим компьютером</div><input type="text" id="remote_id" class="outline-focus" placeholder="Enter Remote ID"><div class="right-buttons"><button class="button outline" id="file-transfer">Передача файлов</button><button class="button" id="connect">Подключиться</button></div><div id="agent-desktop"></div><div id="public-login"></div></div></div></div></div><dialog id="connection-error"></dialog>`;
const expected = {idle:'Войти в RustDesk через браузер',opening:'Открываем браузер…',waiting:'Завершите вход в браузере',signed_in:'Вход в RustDesk выполнен',timeout:'Время вышло. Войдите ещё раз',browser:'Проверьте браузер по умолчанию и повторите вход',failed:'Не удалось войти. Проверьте сеть и повторите вход',storage:'Не удалось открыть сохранённый вход. Войдите заново',verification:'RustDesk запросил дополнительную проверку. Выберите другой способ входа',expired:'Сессия истекла. Войдите снова',logout_failed:'Не удалось удалить данные входа. Повторите выход',signing_out:'Выходим из RustDesk…',local_only:'Вы вышли на этом ПК. Сервер не подтвердил выход'};
const labels = Object.fromEntries(['google','github','microsoft','cancel','logout'].map(id => [id,label(id)]));
const output = path.join(root,'.agent-build');
async function checkPersonalDesktop(page, width, dark) {
  const shortcut = page.getByRole('button', {name:'Мой RDP'});
  const input = page.locator('#remote_id');
  const connect = page.locator('#connect');
  const error = page.locator('#connection-error');
  const state = {available:true, registered:true};
  const setDesktop = current => page.evaluate(s => window.setDesktop(s), current);
  const calls = () => page.evaluate(() => [window.desktopCalls, window.connectionCalls]);
  assert.equal(await shortcut.count(), 0);
  await page.evaluate(() => { window.desktopCalls = []; window.connectionCalls = []; });
  await setDesktop(state);
  await shortcut.hover();
  const bounds = await shortcut.boundingBox();
  const card = await page.locator('.card-connect').boundingBox();
  assert(bounds.x >= card.x && bounds.y >= card.y &&
    bounds.x + bounds.width <= card.x + card.width &&
    bounds.y + bounds.height <= card.y + card.height);
  assert.equal(await shortcut.evaluate(el => el.scrollWidth <= el.clientWidth + 1), true);
  await shortcut.click();
  await shortcut.focus();
  await page.keyboard.press('Enter');
  assert.deepEqual(await calls(), [['',''],[]]);
  assert.equal(await input.inputValue(), '123 456 789');
  await page.screenshot({path:path.join(output,`personal-desktop-browser-${width}-${dark?'dark':'light'}.png`)});

  await input.fill('780 654 321');
  await connect.click();
  await input.press('Enter');
  assert.deepEqual(await calls(), [['','','780654321','780654321'],[]]);
  await input.fill('123456789');
  await connect.click();
  assert.deepEqual(await calls(), [
    ['','','780654321','780654321','123456789'],
    [['123456789','connect',false]]
  ]);
  await input.fill('780 654 321');
  await page.locator('#file-transfer').click();
  await input.fill('780654321/r');
  await connect.click();
  await input.fill(' ');
  await input.press('Enter');
  assert.deepEqual(await calls(), [
    ['','','780654321','780654321','123456789'],
    [['123456789','connect',false],['780654321','file-transfer',false],['780654321','connect',true]]
  ]);
  await input.fill('101202303');
  await connect.click();
  assert.equal(await error.textContent(), 'You cannot connect to your own computer');
  await page.keyboard.press('Escape');

  await input.fill('780 654 321');
  for (const result of ['blocked','throw']) {
    await setDesktop({...state,result});
    await input.press('Enter');
    assert.equal(await error.isVisible(), true);
    assert.equal(await error.textContent(), 'Не удалось открыть личный RDP.');
    await page.keyboard.press('Escape');
    assert.equal(await error.isVisible(), false);
  }
  const [desktopBefore, connectionsBefore] = await calls();
  assert.deepEqual(desktopBefore, ['','','780654321','780654321','123456789','780654321','780654321']);
  assert.equal(connectionsBefore.length, 3);
  await setDesktop({...state,public:false});
  assert.equal(await shortcut.count(), 0);
  await connect.click();
  await setDesktop({...state,portable:false});
  assert.equal(await shortcut.count(), 0);
  await connect.click();
  assert.deepEqual(await calls(), [
    desktopBefore,[...connectionsBefore,['780654321','connect',false],['780654321','connect',false]]
  ]);
}

(async () => {
  fs.mkdirSync(output,{recursive:true});
  const browser = await chromium.launch({headless:true,executablePath:process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH || undefined});
  const receipts=[];
  try {
    for (const [width,height] of [[850,500],[900,600],[1280,800]]) for (const dark of [false,true]) {
      const page = await browser.newPage({viewport:{width,height}}), errors=[], requests=[];
      page.on('pageerror', e => errors.push(e.message));
      page.on('request', req => requests.push(req.url()));
      await page.setContent(`<html class="${dark?'darktheme':''}"><head><meta charset="utf-8"><style>${css}\n${bridgeCss}</style></head><body>${markup}</body></html>`);
      await page.evaluate(({logic,labels,events,desktopLogic,idLogic,desktopLabel,desktopClick}) => {
        window.calls=[]; window.connectionCalls=[]; window.desktopCalls=[];
        const remoteId = document.querySelector('#remote_id');
        const connect = document.querySelector('#connect');
        const errorDialog = document.querySelector('#connection-error');
        const msgbox = (_type, _title, message) => {
          errorDialog.textContent = message;
          errorDialog.showModal();
        };
        let desktop = {};
        const handler = {
          is_agent_portable: () => desktop.portable ?? true,
          using_public_server: () => desktop.public ?? true,
          set_remote_id: () => {},
          handle_relay_id: id => id.replace(/[/\\]r$/, ''),
          new_remote: (...args) => window.connectionCalls.push(args),
          agent_desktop_available: () => desktop.available ?? false,
          agent_desktop_open: id => {
            window.desktopCalls.push(id);
            if (!desktop.registered || (id && id !== '780654321')) return 'unmatched';
            if (desktop.result === 'throw') throw Error('fixture error');
            return desktop.result ?? 'opened';
          }
        };
        const make = new Function('handler', 'app', 'my_id', 'msgbox', `
          ${idLogic}
          ${desktopLogic}
          return {
            connect: createNewConnect,
            available: agentDesktopAvailability,
            activate: () => { ${desktopClick} }
          };
        `);
        const route = make(handler, {remote_id:remoteId}, '101202303', msgbox);
        window.setDesktop = state => {
          desktop = state;
          const container = document.querySelector('#agent-desktop');
          container.replaceChildren();
          container.hidden = !route.available();
          if (container.hidden) return;
          const action = document.createElement('button');
          action.className = 'button outline';
          action.id = 'agent-desktop-open';
          action.textContent = desktopLabel;
          action.addEventListener('click', route.activate);
          container.append(action);
        };
        window.setDesktop({});
        document.querySelectorAll('#connect,#file-transfer').forEach(el =>
          el.addEventListener('click', () => route.connect(remoteId.value, el.id)));
        remoteId.addEventListener('keydown', event => {
          if (event.key === 'Enter' && !event.ctrlKey && !event.altKey && !event.metaKey) {
            event.preventDefault();
            connect.focus();
            connect.click();
          }
        });
        const calculate = new Function('state', `${logic}; return {pending,message};`);
        window.setLogin = state => {
          const login=document.querySelector('#public-login');
          login.style.display=state==='private'?'none':'flex';
          login.replaceChildren();
          if(state==='private') return;
          const {pending,message}=calculate(state);
          const status=document.createElement('div');status.id='public-status';status.textContent=message;login.append(status);
          const button = id => {const el=document.createElement('button');el.className='button outline';el.id='public-'+id;el.textContent=labels[id];el.addEventListener('click',()=>{const event=events.find(e=>e.id===id);window.calls.push({method:event.method,arg:event.arg});});return el;};
          if(pending) login.append(button('cancel'));
          else if(state==='signed_in'||state==='logout_failed') login.append(button('logout'));
          else if(state!=='signing_out') {const providers=document.createElement('div');providers.id='public-providers';['google','github','microsoft'].forEach(id=>providers.append(button(id)));login.append(providers);}
        };
      },{logic,labels,events,desktopLogic,idLogic,desktopLabel,desktopClick});
      await page.locator('#remote_id').fill('123456789');
      const problems=[];
      for(const [state,message] of Object.entries(expected)) {
        await page.evaluate(s=>window.setLogin(s),state);
        assert.equal(await page.locator('#public-status').textContent(),message);
        assert.equal(await page.locator('#remote_id').inputValue(),'123456789');
        const want = ['opening','waiting'].includes(state)?['cancel']:['signed_in','logout_failed'].includes(state)?['logout']:state==='signing_out'?[]:['google','github','microsoft'];
        assert.deepEqual(await page.locator('#public-login button').evaluateAll(nodes=>nodes.map(n=>n.id.replace('public-',''))),want);
        assert.equal(await page.locator('#public-login input, #public-verify, input[name=verification_code]').count(),0);
        const geometry=await page.locator('#public-login').evaluate(el=>[el,...el.querySelectorAll('*')].map(e=>({id:e.id,sw:e.scrollWidth,cw:e.clientWidth,sh:e.scrollHeight,ch:e.clientHeight,text:e.textContent})).filter(x=>x.sw>x.cw+1||x.sh>x.ch+1));
        if(geometry.length) problems.push({state,geometry});
      }
      await page.evaluate(()=>window.setLogin('private'));assert.equal(await page.locator('#public-login').isVisible(),false);
      assert.equal(await page.locator('#remote_id').inputValue(),'123456789');
      for(const id of ['google','github','microsoft']) {await page.evaluate(()=>window.setLogin('idle'));await page.locator('#public-'+id).focus();await page.keyboard.press('Enter');}
      await page.evaluate(()=>window.setLogin('waiting'));await page.locator('#public-cancel').click();
      await page.evaluate(()=>window.setLogin('signed_in'));await page.locator('#public-logout').click();
      assert.deepEqual(await page.evaluate(()=>window.calls),events.map(e=>({method:e.method,arg:e.arg})));
      await page.evaluate(()=>window.setLogin('timeout'));await page.locator('#public-google').click();
      assert.deepEqual((await page.evaluate(()=>window.calls)).at(-1),{method:'agent_login_start',arg:'google'});
      assert.deepEqual(await page.evaluate(()=>window.connectionCalls),[]);
      await page.locator('#connect').focus();await page.keyboard.press('Enter');await page.locator('#file-transfer').click();
      assert.deepEqual(await page.evaluate(()=>window.connectionCalls),[['123456789','connect',false],['123456789','file-transfer',false]]);
      assert.deepEqual(errors,[]);assert.deepEqual(requests,[]);
      await page.evaluate(()=>window.setLogin('idle'));
      if(width===900) await page.screenshot({path:path.join(output,`login-browser-${width}-${dark?'dark':'light'}.png`)});
      await checkPersonalDesktop(page, width, dark);
      assert.deepEqual(errors,[]);assert.deepEqual(requests,[]);
      receipts.push({width,height,dark,states:Object.keys(expected).length+1,personalDesktop:true,problems,errors,requests});
      await page.close();
    }
    fs.writeFileSync(path.join(output,'login-browser-results.json'),JSON.stringify({fixture:true,nativeSciter:false,realLogin:false,receipts},null,2));
    console.log(JSON.stringify(receipts));
    assert(receipts.every(r=>r.problems.length===0),'Text overflow detected; see login-browser-results.json');
  } finally {await browser.close();}
})().catch(err=>{console.error(err);process.exitCode=1;});
