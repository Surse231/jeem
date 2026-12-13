(() => {
  'use strict';
  const root = document.getElementById('view-social');
  const nav = root.querySelector('nav'), content = root.querySelector('.social-content');
  const notice = root.querySelector('.social-notice');
  const api = 'https://lwaandxqmdjjxzmaeamn.supabase.co/rest/v1/rpc/jeem_social';
  const apikey = 'sb_publishable_wErODNtnD3lLpYpe2z-v_g_1pn-39hs';
  const keyPattern = /^[a-f0-9]{64}$/;
  const avatarPattern = /^data:image\/jpeg;base64,[a-zA-Z0-9+/=]+$/;
  let key = '', me, peer, tab = 'friends', period = 'month', generation = 0, polling = false;
  let seconds = 0, plays = 0, sendingStats = false, lastSync = 0, lastId = 0, firstId = 0;
  const active = () => root.classList.contains('active') && !document.hidden;
  const esc = value => String(value ?? '').replaceAll('&','&amp;').replaceAll('<','&lt;').replaceAll('>','&gt;').replaceAll('"','&quot;');
  const button = (action,label,id='',cls='') => `<button type="button" data-action="${action}" data-id="${esc(id)}" class="${cls}">${esc(label)}</button>`;
  const avatar = p => `<span class="sc-avatar">${avatarPattern.test(p.avatar || '') ? `<img alt="" src="${p.avatar}">` : esc((Array.from(p.nick || '?')[0] || '?').toUpperCase())}</span>`;
  const publicCode = () => `<button type="button" class="sc-code" data-action="copy-code" title="Скопировать код для друзей">
    Мой код · #${esc(me.id.slice(0,8))}
    <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><rect x="8" y="8" width="13" height="13" rx="3"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v9a1 1 0 0 0 1 1h1"/></svg>
    <span aria-live="polite"></span></button>`;
  const name = p => `${avatar(p)}<div class="sc-name"><strong>${esc(p.nick)}</strong>${p.id===me?.id ? publicCode() : `<small>#${esc(p.id.slice(0,8))}</small>`}</div>`;
  const empty = text => `<p class="sc-empty">${esc(text)}</p>`;
  const status = text => { notice.textContent = text; };
  const errorText = e => ({
    friends_only:'Чат доступен только друзьям.', unknown_key:'Ключ не найден. Проверьте его и попробуйте ещё раз.',
    slow_down:'Подождите пару секунд и повторите.', storage:'Не удалось сохранить вход на устройстве.',
    invalid:'Проверьте данные профиля.', key:'Введите личный ключ из 64 символов.'
  })[e.message] || 'Не удалось связаться с Jeem. Проверьте соединение и попробуйте ещё раз.';

  async function rpc(action,args={},token=key) {
    if (!keyPattern.test(token)) throw Error('key');
    const response = await fetch(api,{method:'POST',credentials:'omit',referrerPolicy:'no-referrer',
      headers:{apikey,'Content-Type':'application/json'},body:JSON.stringify({token,action,args}),
      signal:AbortSignal.timeout(12000)});
    const data = await response.json();
    if (!response.ok) throw Error(data.message);
    return data;
  }

  async function localAvatar() {
    const src = localStorage.getItem('jeem_user_avatar') || '';
    if (!/^data:image\/(png|jpeg|webp|gif);base64,/i.test(src)) return '';
    const img = new Image();
    img.src = src;
    await img.decode();
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 80;
    const size = Math.min(img.width,img.height);
    canvas.getContext('2d').drawImage(img,(img.width-size)/2,(img.height-size)/2,size,size,0,0,80,80);
    return canvas.toDataURL('image/jpeg',.72);
  }

  const restoreForm = '<form data-form="restore"><label>Уже есть профиль?<input type="password" name="key" placeholder="Личный ключ" autocomplete="off" required></label><button>Войти по ключу</button></form>';
  function profileForm() {
    const nick = me?.nick || (localStorage.getItem('jeem_user_nickname') || '').slice(0,32);
    return `<div class="sc-panel">
      ${me ? `<div class="sc-row">${name(me)}</div>` : '<h2>Слушайте вместе</h2><p>Находите друзей, общайтесь и участвуйте в рейтинге слушателей.</p>'}
      <form data-form="profile">
        <label>Ник в сообществе<input name="nick" maxlength="32" value="${esc(nick)}" required pattern=".*\\S.*" placeholder="Придумайте ник"></label>
        <label><input type="checkbox" name="avatar"> Взять фото из локального профиля</label>
        ${me?.avatar ? '<label><input type="checkbox" name="clear"> Убрать фото из облака</label>' : ''}
        ${me ? `<label><input type="checkbox" name="ranked" ${me.ranked?'checked':''}> Участвовать в рейтинге</label>
          <p>Другие увидят время и число прослушиваний с момента включения. Без названий песен. При отключении ваши результаты скроются.</p>` :
          '<p>Ник и выбранное фото будут видны другим пользователям Jeem. Рейтинг изначально выключен. Вход сохранится на этом компьютере.</p>'}
        <button class="sc-primary">${me?'Сохранить':'Создать облачный профиль'}</button>
      </form>
      ${me ? `<hr><h3>Вход на другом устройстве</h3><p>Сохраните личный ключ. Он даёт доступ к профилю и переписке. Не отправляйте его другим людям.</p>
        ${button('copy','Скопировать личный ключ')} ${button('logout','Выйти')}` :
        `<hr>${restoreForm}`}
      </div>`;
  }

  let contacts = [];
  function rows(list) {
    return list.map(p => {
      const actions = p.relation==='friend' ? button('chat',p.unread?'Новое сообщение':'Написать',p.id,'sc-primary') + button('unfriend','Убрать',p.id) :
        p.relation==='incoming' ? button('accept','Принять',p.id,'sc-primary') + button('remove','Отклонить',p.id) :
        p.relation==='sent' ? button('remove','Отозвать заявку',p.id) : button('invite','Добавить',p.id,'sc-primary');
      return `<div class="sc-row">${name(p)}${actions}</div>`;
    }).join('');
  }

  async function screen(next=tab, query='') {
    tab = next;
    const stamp = ++generation;
    status('');
    nav.innerHTML = me ? [['friends','Друзья'],['chat','Чаты'],['top','Топ слушателей'],['profile','Мой профиль']]
      .map(([id,label])=>button('tab',label,id,id===tab?'selected':'')).join('') : '';
    if (!me || tab==='profile') { content.innerHTML=profileForm(); return; }
    content.innerHTML=empty('Загрузка…');
    try {
      if (tab==='top') {
        const list = await rpc('top',{period});
        if (stamp!==generation) return;
        content.innerHTML=`<div class="sc-tools">${button('period','За месяц','month',period==='month'?'selected':'')}
          ${button('period','За всё время','all',period==='all'?'selected':'')}</div>
          ${me.ranked?'':'<p>Вы не участвуете в рейтинге. Включить участие можно в разделе «Мой профиль».</p>'}
          ${list.map(p=>`<div class="sc-row ${p.id===me.id?'sc-self':''}"><b>${p.place}</b>${name(p)}
            <small>${p.plays} просл.</small><strong>${Math.floor(p.seconds/3600)} ч ${Math.floor(p.seconds%3600/60)} мин</strong></div>`).join('')||empty('Здесь появятся первые слушатели.') }`;
      } else if(tab==='chat' && peer) {
        lastId=firstId=0;
        content.innerHTML=`<div class="sc-conversation"><div class="sc-row">${button('back','← Чаты')}${name(peer)}</div>
          <div class="sc-log" role="log"></div><form data-form="send" class="sc-tools">
          <input name="body" aria-label="Сообщение" placeholder="Сообщение" maxlength="1500" required autocomplete="off"><button class="sc-primary">Отправить</button></form></div>`;
        await messages('initial');
      } else {
        const list = await rpc(query?'find':'friends',{query});
        if (stamp!==generation) return;
        contacts=list;
        const group=(relation,title)=>{
          const filtered=list.filter(p=>p.relation===relation);
          return filtered.length ? `<h3>${title}</h3>${rows(filtered)}` : '';
        };
        if(tab==='chat') {
          content.innerHTML=group('friend','Личные сообщения') || empty('Добавьте друга, чтобы начать переписку.');
        } else {
          content.innerHTML=`<form class="sc-tools" data-form="find"><input name="query" value="${esc(query)}" placeholder="Найти по нику или коду" aria-label="Поиск друзей" minlength="2" maxlength="36" required>
            <button class="sc-primary">Найти</button>${query?button('back','Сбросить'):''}</form>
            ${publicCode()}` + (query ? rows(list)||empty('Никого не нашли') :
            group('incoming','Входящие заявки')+group('friend','Мои друзья')+group('sent','Отправленные заявки') || empty('Здесь появятся друзья. Найдите их по нику или коду.'));
        }
      }
    } catch(e) {
      if(stamp===generation) { status(errorText(e)); if(!content.querySelector('.sc-log'))content.textContent=''; }
    }
  }

  async function messages(mode='poll',body='') {
    const log=content.querySelector('.sc-log');
    if(!log || !peer) return;
    const args={peer:peer.id};
    if(mode==='older') args.before=firstId;
    else if(lastId) args.after=lastId;
    if(body) args.body=body;
    const list=await rpc(body?'send':'chat',args);
    if(!log.isConnected) return;
    if(!list.length && !lastId) { log.innerHTML=empty('Начните разговор'); return; }
    const older=mode==='older', oldHeight=log.scrollHeight;
    const atEnd=oldHeight-log.clientHeight-log.scrollTop<64;
    const html=list.filter(m=>older?m.id<firstId:m.id>lastId).map(m=>{
      firstId=Math.min(firstId||m.id,m.id);
      lastId=Math.max(lastId,m.id);
      return `<div class="sc-msg ${m.sender===me.id?'mine':''}">${esc(m.body)}<small>${new Date(m.sent).toLocaleString('ru',{day:'numeric',month:'short',hour:'2-digit',minute:'2-digit'})}</small></div>`;
    }).join('');
    log.querySelector('.sc-empty')?.remove();
    if(older || mode==='initial') log.querySelector('button')?.remove();
    if(html) log.insertAdjacentHTML(older?'afterbegin':'beforeend',html);
    if((older || mode==='initial') && list.length===50) log.insertAdjacentHTML('afterbegin',button('older','Предыдущие сообщения'));
    if(older) log.scrollTop+=log.scrollHeight-oldHeight;
    else if(atEnd || mode==='initial' || body) log.scrollTop=log.scrollHeight;
  }

  let identityLocked = false;
  const ready = window.electronAPI.socialIdentity().then(saved=>{
    identityLocked = saved === false;
    if(keyPattern.test(saved)) key=saved;
  });
  async function open() {
    await ready;
    if(identityLocked) {
      nav.innerHTML='';
      content.innerHTML=empty('Windows не смогла открыть сохранённый ключ. Войдите в исходную учётную запись Windows или восстановите профиль по личному ключу.') +
        restoreForm;
      return;
    }
    if(key && !me) {
      try { me=await rpc('me'); }
      catch(e) {
        nav.innerHTML='';
        content.innerHTML=empty('Профиль недоступен. Нажмите ↻ для повторной загрузки.')+button('logout','Выйти');
        status(errorText(e)); return;
      }
    }
    return screen();
  }

  root.addEventListener('click',async event=>{
    const btn=event.target.closest('[data-action]');
    if(!btn || btn.disabled) return;
    const {action,id}=btn.dataset;
    btn.disabled=true;
    try {
      if(action==='refresh') { if(key) me=await rpc('me'); await open(); }
      else if(action==='tab' || action==='back') { peer=null; await screen(id||tab); }
      else if(action==='period') { period=id; await screen(); }
      else if(action==='chat') { peer=contacts.find(p=>p.id===id); await screen('chat'); }
      else if(action==='older') await messages('older');
      else if(action==='copy-code') {
        const feedback=btn.querySelector('span');
        clearTimeout(btn.feedbackTimer);
        try {
          await navigator.clipboard.writeText(me.id.slice(0,8));
          feedback.textContent='Скопировано';
        } catch {
          feedback.textContent='Не удалось скопировать';
        }
        btn.feedbackTimer=setTimeout(()=>{ feedback.textContent=''; },1800);
      } else if(action==='copy') {
        try {
          await navigator.clipboard.writeText(key);
          status('Ключ скопирован. Сохраните его в менеджере паролей.');
        } catch {
          status('Не удалось скопировать ключ.');
        }
      } else if(action==='logout' || action==='unfriend') {
        btn.dataset.action=action==='logout'?'exit':'remove';
        btn.textContent=action==='logout'?'Ключ сохранён, выйти':'Подтвердить';
        status(action==='logout'?'Без ключа вернуться в профиль не получится.':'Чат станет недоступен обоим участникам.');
      } else if(action==='exit') {
        if(!await window.electronAPI.saveSocialIdentity(null)) throw Error('storage');
        key=''; me=peer=null; contacts=[]; seconds=plays=0;
        await screen('friends');
      } else if(['invite','accept','remove'].includes(action)) {
        await rpc(action,{peer:id});
        await screen('friends');
      }
    } catch(e) { status(errorText(e)); }
    finally { btn.disabled=false; }
  });

  root.addEventListener('submit',async event=>{
    event.preventDefault();
    const form=event.target, btn=form.querySelector('button');
    if(btn.disabled) return;
    const data=new FormData(form), kind=form.dataset.form;
    btn.disabled=true; status('');
    try {
      if(kind==='find') {
        await screen('friends',data.get('query').trim().replace(/^#/,''));
      } else if(kind==='send') {
        const body=data.get('body').trim();
        if(!body) return;
        await messages('send',body);
        if(form.elements.body.value===data.get('body')) form.elements.body.value='';
        form.elements.body.focus();
      } else {
        const args={};
        if(kind==='profile') {
          args.nick=data.get('nick').trim();
          if(!args.nick) throw Error('invalid');
          if(data.has('clear')) args.avatar='';
          else if(data.has('avatar')) {
            args.avatar=await localAvatar();
            if(!args.avatar) return status('Сначала выберите фотографию в локальном профиле Jeem.');
          }
        }
        if(!me) {
          const creating=kind==='profile';
          const token=creating ? Array.from(crypto.getRandomValues(new Uint8Array(32)),b=>b.toString(16).padStart(2,'0')).join('') : data.get('key').trim().toLowerCase();
          const profile=await rpc(creating?'create':'me',args,token);
          if(!await window.electronAPI.saveSocialIdentity(token)) throw Error('storage');
          identityLocked=false;
          key=token; me=profile;
          await screen(creating?'profile':'friends');
          if(creating) status('Профиль создан. Скопируйте и сохраните личный ключ ниже.');
        } else {
          args.ranked=data.has('ranked');
          me=await rpc('profile',args);
          if(!me.ranked) seconds=plays=0;
          await screen();
          status('Сохранено');
        }
      }
    } catch(e) { status(errorText(e)); }
    finally { btn.disabled=false; }
  });

  setInterval(async()=>{
    if(!active() || polling || !peer || tab!=='chat') return;
    polling=true;
    try { await messages(); }
    catch(e) { if(active() && peer) status(errorText(e)); }
    finally { polling=false; }
  },5000);

  async function flush() {
    if(!me?.ranked || sendingStats || seconds<1 || Date.now()-lastSync<10000) return;
    const delta=Math.min(120,Math.floor(seconds)), count=Math.min(plays,4), owner=key;
    lastSync=Date.now(); sendingStats=true;
    try {
      const saved=await rpc('listen',{seconds:delta,plays:count});
      if(key!==owner || !me?.ranked) return;
      if(!saved.ranked) { me.ranked=false; seconds=plays=0; return; }
      seconds=Math.max(0,seconds-delta); plays=Math.max(0,plays-count);
    } catch { /* Retry the pending interval on the next playback tick. */ }
    finally { sendingStats=false; }
  }
  function listen(delta,played) {
    if(!me?.ranked) return;
    seconds=Math.min(seconds+delta,120);
    if(played) plays=Math.min(4,plays+1);
    if(seconds>=30) flush();
  }
  window.JeemSocial={open,listen};
  document.getElementById('native-audio')?.addEventListener('pause',flush);
  ready.then(async()=>{
    if(!key) return;
    const owner=key;
    try {
      const saved=await rpc('me');
      if(key===owner && !me) me=saved;
    } catch { /* The community screen can retry after reconnecting. */ }
  });
})();

