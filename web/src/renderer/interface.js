(() => {
  'use strict';
  const root = document.documentElement;
  const q = s => document.querySelector(s);
  const tr = (ru, en) => localStorage.getItem('jeem_ui_lang') === 'ru' ? ru : en;
  const styles = ['flow','glass','minimal','studio'];
  const key = 'jeem_ui_style';
  const undo = 'jeem_appearance_undo';
  const saved = () => styles.includes(localStorage.getItem(key)) ? localStorage.getItem(key) : 'flow';
  const sync = () => root.dataset.uiStyle = saved();
  const node = (tag, cls, text) => {
    const el = document.createElement(tag);
    el.className = cls;
    if (text != null) el.textContent = text;
    return el;
  };
  const button = (text, action, cls = 'ui-button') => {
    const b = node('button',cls,text);
    b.type = 'button';
    b.onclick = action;
    return b;
  };
  function appearance(section, keys, host = section) {
    const area = node('div','ui-appearance');
    area.translate = false;
    const cards = node('div','ui-cards');
    const actions = node('div','ui-actions');
    const previous = names => JSON.stringify(Object.fromEntries(names.map(k => [k,localStorage.getItem(k)])));
    const restore = button('', () => {
      let values;
      try { values = JSON.parse(localStorage.getItem(undo)); } catch { return; }
      if (!values || typeof values !== 'object' || Array.isArray(values)) return;
      if (Object.keys(values).length === 1 && styles.includes(values[key])) {
        localStorage.setItem(key,values[key]);
        localStorage.removeItem(undo);
        cancel();
        return;
      }
      const next = Object.create(null);
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        next[k] = localStorage.getItem(k);
      }
      for (const k of keys) {
        if (!Object.hasOwn(values,k)) continue;
        if (values[k] === null) delete next[k];
        else if (typeof values[k] === 'string') next[k] = values[k];
      }
      delete next[undo];
      if (window.JeemProfileStore.commit(next)) location.reload();
      else window.showToast(tr('Не удалось вернуть прежний вид. Попробуйте ещё раз.','Could not restore your previous look. Try again.'),'error');
    });
    const apply = button('', () => {
      localStorage.setItem(undo,previous([key]));
      localStorage.setItem(key,root.dataset.uiStyle);
      refresh();
    },'ui-button ui-primary');
    function cancel() { sync(); refresh(); }
    const discard = button('',cancel);
    const custom = button('',() => {
      localStorage.setItem('jeem_pause_custom',localStorage.getItem('jeem_pause_custom') === '1' ? '0' : '1');
      window.JeemUI.applyCustom();
      refresh();
    });
    function refresh() {
      const dirty = root.dataset.uiStyle !== saved();
      [...cards.children].forEach(b => b.setAttribute('aria-pressed',String(b.dataset.choice === root.dataset.uiStyle)));
      apply.hidden = discard.hidden = !dirty;
      restore.hidden = dirty || !localStorage.getItem(undo);
      restore.textContent = tr('Вернуть прежний вид','Restore previous look');
      apply.textContent = tr('Применить','Apply');
      discard.textContent = tr('Отмена','Cancel');
      custom.textContent = localStorage.getItem('jeem_pause_custom') === '1' ? tr('Включить свои темы и CSS','Resume themes & CSS') : tr('Приостановить свои темы и CSS','Pause themes & CSS');
    }
    function render() {
      const labels = [tr('Мягкие акценты','Soft accents'),tr('Матовое стекло','Frosted glass'),tr('Монохром','Monochrome'),tr('Больше треков','Dense rows')];
      cards.replaceChildren();
      styles.forEach((style,i) => {
        const b = button('',() => { root.dataset.uiStyle = style; refresh(); },'ui-choice');
        b.dataset.choice = style;
        b.innerHTML = '<span class="ui-sample" aria-hidden="true"><i></i><i></i><i></i></span>';
        b.append(node('strong','',style[0].toUpperCase()+style.slice(1)),node('small','',labels[i]));
        cards.append(b);
      });
      refresh();
    }
    actions.append(apply,discard,restore,custom);
    area.append(cards,actions);
    host.append(area);
    render();
    window.addEventListener('jeem:langchange',render);
    const view = q('#view-settings');
    const watch = new MutationObserver(() => {
      if ((view && !view.classList.contains('active')) || section.classList.contains('cat-hidden') || host.classList.contains('subpane-hidden')) cancel();
    });
    for (const el of [view,section,host]) if (el) watch.observe(el,{attributes:true,attributeFilter:['class']});
    window.JeemUI.cancelPreview = () => {
      if (!apply.hidden && !q('dialog[open], .modal-backdrop:not(.hidden), .m3-dropdown.open')) {
        cancel();
        cards.querySelector('[aria-pressed="true"], [aria-pressed=true]')?.focus();
        return true;
      }
    };
    window.JeemUI.beforeReset = next => { cancel(); next[undo] = previous(keys); };
  }

  function resizePanel(edge,panel,update,onCompactChange) {
    let wasCompact;
    let drag;
    const storage = 'jeem_right_panel_width';
    const width = () => document.body.clientWidth || innerWidth;
    const limit = () => width() < 980 ? Math.min(420,width()-16) : Math.min(420,width()-684);
    function resize(value,save = false) {
      if (!Number.isFinite(value)) return;
      const w = Math.round(Math.max(260, Math.min(limit(),value)));
      panel.style.setProperty('--right-panel-width',w+'px');
      edge.setAttribute('aria-valuenow',w);
      edge.setAttribute('aria-valuemax',limit());
      if (save) localStorage.setItem(storage,String(w));
      update();
    }
    function restore() {
      const compact = width() < 980;
      document.body.classList.toggle('ui-small',compact);
      if (compact !== wasCompact) {
        wasCompact = compact;
        onCompactChange?.(compact);
      }
      document.body.classList.toggle('ui-tight',width() < 1160);
      const w = parseInt(localStorage.getItem(storage),10);
      resize(w >= 260 && w <= 720 ? w : width() >= 1550 ? 340 : 300);
    }
    edge.tabIndex = 0;
    edge.setAttribute('role','separator');
    edge.setAttribute('aria-orientation','vertical');
    edge.setAttribute('aria-valuemin','260');
    const syncEdgeLabel = () => edge.setAttribute('aria-label',tr('Ширина панели','Panel width'));
    syncEdgeLabel();
    window.addEventListener('jeem:langchange',syncEdgeLabel);
    edge.onpointerdown = e => {
      if (e.button || drag) return;
      edge.setPointerCapture(e.pointerId);
      const rectW = panel.getBoundingClientRect().width;
      const scale = rectW > 0 && panel.offsetWidth > 0 ? panel.offsetWidth / rectW : 1;
      drag = {id:e.pointerId,x:e.clientX,w:panel.offsetWidth || 300,scale};
      document.body.classList.add('is-resizing-panel');
      e.preventDefault();
    };
    edge.onpointermove = e => {
      if (drag?.id === e.pointerId) resize(drag.w + (drag.x - e.clientX)*drag.scale);
    };
    edge.onpointerup = edge.onpointercancel = edge.onlostpointercapture = e => {
      if (drag?.id !== e.pointerId) return;
      const start = drag;
      drag = null;
      document.body.classList.remove('is-resizing-panel');
      if (e.type === 'pointerup' && e.clientX !== start.x) resize(start.w + (start.x - e.clientX)*start.scale,true);
      else restore();
    };
    edge.onkeydown = e => {
      if (!['ArrowLeft','ArrowRight'].includes(e.key)) return;
      e.preventDefault();
      e.stopPropagation();
      resize(panel.offsetWidth + (e.key === 'ArrowLeft' ? 10 : -10),true);
    };
    edge.ondblclick = () => { localStorage.removeItem(storage); restore(); };
    window.addEventListener('resize',restore);
    new ResizeObserver(restore).observe(document.body);
    restore();
  }

  const folderKey = 'jeem_playlist_folders_v1';
  let folder = '', library;
  const normalize = name => name.trim().normalize('NFKC').replace(/\s+/g,' ').toLowerCase();
  function readFolders() {
    let data;
    try { data = JSON.parse(localStorage.getItem(folderKey)); } catch {}
    const folders = [];
    if (data?.version === 1 && Array.isArray(data.folders)) {
      for (const f of data.folders) {
        if (typeof f?.id === 'string' && f.id && typeof f.name === 'string' && normalize(f.name) && !folders.some(x => x.id === f.id)) folders.push(f);
      }
    }
    const links = Object.create(null);
    for (const [id,target] of Object.entries(data?.links || {})) if (folders.some(f => f.id === target)) links[id] = target;
    return {version:1,folders,links};
  }
  function edit(mode,id) {
    const data = readFolders();
    const current = data.folders.find(f => f.id === id);
    if ((mode === 'delete' || mode === 'rename') && !current) return;
    if (q('.ui-dialog[open]')) return;
    window.__jeemClearOrphanedOverlays?.();
    const dialog = node('dialog','ui-dialog');
    dialog.translate = false;
    const form = node('form','');
    const move = mode === 'move', remove = mode === 'delete';
    const title = move ? tr('Переместить в папку','Move to folder') : remove ? tr('Удалить папку?','Delete folder?') : current ? tr('Переименовать','Rename') : tr('Новая папка','New folder');
    const field = node(move ? 'select':'input','');
    field.setAttribute('aria-label',title);
    if (move) {
      field.add(new Option(tr('Без папки','Library root'),''));
      data.folders.forEach(f => field.add(new Option(f.name,f.id)));
      field.value = data.links[id] || '';
    } else field.value = current?.name || '';
    const error = node('span','ui-error');
    error.setAttribute('role','alert');
    const actions = node('div','ui-actions');
    const submit = node('button','ui-button ui-primary', remove ? tr('Удалить','Delete') : tr('Сохранить','Save'));
    actions.append(button(tr('Отмена','Cancel'),()=>dialog.close()),submit);
    form.append(node('h3','',title),remove ? node('p','',current.name + tr(' — плейлисты останутся в библиотеке.',' — playlists will stay in the library.')) : field,error,actions);
    form.onsubmit = e => {
      e.preventDefault();
      if (!dialog.open) return;
      if (move) {
        if (field.value) data.links[id] = field.value;
        else delete data.links[id];
      } else if (remove) {
        data.folders = data.folders.filter(f => f !== current);
        for (const k of Object.keys(data.links)) if (data.links[k] === id) delete data.links[k];
      } else {
        const name = field.value.trim();
        if (!normalize(name) || data.folders.some(f => f !== current && normalize(name) === normalize(f.name))) {
          error.textContent = tr('Введите уникальное непустое имя','Enter a unique, non-empty name');
          return;
        }
        if (current) current.name = name;
        else data.folders.push({id:crypto.randomUUID(),name});
      }
      try { localStorage.setItem(folderKey,JSON.stringify(data)); }
      catch { error.textContent = tr('Не удалось сохранить','Unable to save'); return; }
      dialog.close();
      library();
    };
    dialog.append(form);
    document.body.append(dialog);
    dialog.onclose = () => dialog.remove();
    dialog.showModal();
    if (remove) actions.firstChild.focus();
    else field.focus();
  }

  function duration(tracks) {
    let seconds = 0, missing = false;
    for (const track of tracks) {
      const value = Number(track?.duration) > 0 ? Number(track.duration) : Number(track?.durationMs)/1000;
      if (Number.isFinite(value) && value > 0) seconds += value;
      else missing = true;
    }
    const time = Math.round(seconds);
    return {seconds,label:seconds ? (missing ? '≈ ' : '') + (time >= 3600 ? Math.floor(time/3600)+':' : '') + String(Math.floor(time/60)%60).padStart(time >= 3600 ? 2 : 1,'0')+':'+String(time%60).padStart(2,'0') : '—'};
  }
  function count(n) {
    const plural = new Intl.PluralRules('ru').select(n);
    return n+' '+tr(({one:'трек',few:'трека',many:'треков'})[plural],n === 1 ? 'track':'tracks');
  }
  const VALID_LIB_SORTS = ['recent','name','tracks','duration'];
  function playlists(api) {
    library = () => playlists(api);
    const list = q('#playlists-page-list');
    if (!list) return;
    list.translate = false;
    window.__jeemClearOrphanedOverlays?.();
    const search = q('#playlists-page-search');
    const term = normalize(search ? search.value : '');
    const {folders,links} = readFolders();
    const current = folders.find(f => f.id === folder);
    if (!current) folder = '';
    const grid = localStorage.getItem('jeem_playlist_view') !== 'list';
    const rawSort = localStorage.getItem('jeem_playlist_sort');
    const libSort = localStorage.getItem('jeem_playlist_lib_sort');
    const sort = VALID_LIB_SORTS.includes(rawSort) ? rawSort : (VALID_LIB_SORTS.includes(libSort) ? libSort : 'recent');
    const go = id => { folder = id; if (search) search.value = ''; library(); };
    let tools = q('.ui-library-tools');
    if (!tools) {
      tools = node('div','ui-library-tools');
      tools.translate = false;
      list.before(tools);
    }
    tools.replaceChildren();
    if (current) tools.append(button('← '+current.name,()=>go('')));
    else tools.append(button(tr('+ Папка','+ Folder'),()=>edit('new')));
    const order = node('select','ui-button');
    order.setAttribute('aria-label',tr('Сортировка','Sort'));
    for (const [k,label] of Object.entries({recent:tr('Недавние','Recent'),name:tr('Название','Name'),tracks:tr('Число треков','Tracks'),duration:tr('Длительность','Duration')})) order.add(new Option(label,k,false,k===sort));
    order.onchange = () => {
      localStorage.setItem('jeem_playlist_lib_sort', order.value);
      localStorage.setItem('jeem_playlist_sort', order.value);
      library();
      q('.ui-library-tools select')?.focus();
    };
    tools.append(order,button(grid ? tr('Список','List') : tr('Сетка','Grid'),() => {
      localStorage.setItem('jeem_playlist_view',grid ? 'list':'grid');
      library();
      tools.lastChild.focus();
    }));
    list.replaceChildren();
    list.classList.toggle('ui-grid',grid);
    let recent;
    try { recent = JSON.parse(localStorage.getItem('jeem_recent_playlist_ids')); } catch {}
    const ranks = new Map((Array.isArray(recent) ? recent : []).map((id,i)=>[String(id),i]));
    const items = api.get().filter(Boolean).map(p => {
      const tracks = Array.isArray(p.tracks) ? p.tracks : [];
      const id = String(p.id);
      return {p,tracks,id,name:String(p.name || tr('Без названия','Untitled')),time:duration(tracks),pin:api.pinned(p.id),path:folders.find(f => f.id === links[id])};
    });
    const visible = items.filter(i => (!folder || i.path === current) && (!term || normalize(i.name).includes(term) || normalize(i.path?.name || '').includes(term)));
    visible.sort((a,b) => sort === 'tracks' ? b.tracks.length-a.tracks.length : sort === 'name' ? a.name.localeCompare(b.name) : sort === 'duration' ? b.time.seconds-a.time.seconds : (ranks.get(a.id) ?? Infinity)-(ranks.get(b.id) ?? Infinity));
    function card({p,tracks,id,name,time,pin,path}) {
      const item = node('article','ui-playlist');
      item.dataset.playlistId = id;
      const open = button('',()=>api.open(p.id),'ui-open');
      const cover = node('span','ui-cover');
      api.cover(cover,p,88);
      const info = node('span','ui-description');
      const label = node('strong','',name);
      label.title = name;
      info.append(label,node('small','',(pin ? '◆ ' : '')+(path && !folder ? path.name+' / ' : '')+count(tracks.length)+' · '+time.label));
      open.append(cover,info);
      const controls = node('div','ui-controls');
      const play = button('▶',()=>api.play(tracks[0],tracks,0,'playlist'));
      play.disabled = !tracks.length;
      play.title = tr('Слушать','Play');
      const menu = button('•••',e => api.menu(e,p.id));
      menu.title = tr('Ещё','More');
      controls.append(play,menu);
      item.append(open,controls);
      item.oncontextmenu = e => { e.preventDefault(); api.menu(e,p.id); };
      list.append(item);
    }
    visible.filter(i=>i.pin).forEach(card);
    if (!folder) for (const f of folders) {
      if (term && !normalize(f.name).includes(term)) continue;
      const row = node('article','ui-folder');
      const open = button('▰  '+f.name+'  ·  '+items.filter(i=>i.path === f).length,()=>go(f.id));
      open.title = f.name;
      const rename = button('✎',()=>edit('rename',f.id));
      rename.title = tr('Переименовать','Rename');
      const del = button('×',()=>edit('delete',f.id));
      del.title = tr('Удалить папку','Delete folder');
      row.append(open,rename,del);
      list.append(row);
    }
    visible.filter(i=>!i.pin && (folder || term || !i.path)).forEach(card);
    if (!list.children.length) list.append(node('p','empty-hint',term ? tr('Ничего не найдено','No matches') : tr('Здесь пока нет плейлистов','No playlists yet')));
  }
  window.JeemUI = {sync,appearance,resizePanel,playlists,move:id=>edit('move',String(id)),tr,count,duration};
})();
