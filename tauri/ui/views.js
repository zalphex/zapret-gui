(function installViews(){
  const titles={status:"Статус",components:"Установка и тесты",filters:"Настройка обхода",settings:"Настройки"};
  const labels={managed:"Запущен панелью",external:"Запущен вне панели",unknown:"Источник неизвестен",stopped:"Остановлен"};
  const glyphs={signal:"E9D9",refresh:"E72C",download:"E896",open:"E8A7",folder:"E8B7",diag:"E9D9",play:"E768",stop:"E71A",zap:"E945",tg:"E724",chevron:"E76C",controls:"E9E9",game:"E7FC",list:"E8FD",shield:"EA18",copy:"E8C8",back:"E72B",gear:"E713"};
  function esc(value){return String(value??"").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));}
  function icon(name){return `<i class="icon" aria-hidden="true">&#x${glyphs[name]};</i>`;}
  function button(action,label,{symbol,primary=false,small=false,ghost=false,danger=false,disabled=false,id="",value=""}={}){
    const classes=["btn",primary&&"primary",small&&"small",ghost&&"ghost",danger&&"danger"].filter(Boolean).join(" ");
    return `<button type="button" class="${classes}" data-action="${esc(action)}" data-id="${esc(id)}" data-value="${esc(value)}"${disabled?" disabled":""}>${symbol?icon(symbol):""}${esc(label)}</button>`;
  }
  function options(items,value){return items.map(item=>{const [key,label]=Array.isArray(item)?item:[item,item];return `<option value="${esc(key)}"${value===key?" selected":""}>${esc(label)}</option>`;}).join("");}
  function emblem(c){return `<span class="emblem ${c.id==="zapret"?"zap":"tg"}">${icon(c.id==="zapret"?"zap":"tg")}</span>`;}
  function state(c){return c.origin==="stopped"&&!c.installed?"Не установлен":labels[c.origin]||"Неизвестно";}
  function running(c){return c.origin==="managed"||c.origin==="external";}
  function time(at){return new Date(at*1000).toLocaleTimeString("ru-RU",{hour:"2-digit",minute:"2-digit",second:"2-digit"});}
  function logs(rows,count){return `<div class="panel log">${rows.length?rows.slice(-count).reverse().map(l=>`<div class="log-row ${esc(l.kind)}"><span class="lamp"></span><span>${esc(l.message)}</span><time>${time(l.at)}</time></div>`).join(""):'<div class="empty-note">Записей пока нет.</div>'}</div>`;}
  function section(title,other=""){return `<div class="section-head"><h2>${esc(title)}</h2>${other}</div>`;}
  function status(s,ui){
    const count=s.components.filter(running).length, installed=s.components.filter(c=>c.installed).length;
    const headline=["Компоненты остановлены","Один компонент активен","Оба компонента активны"][count];
    const active=s.components.filter(running);
    const hint=count===2&&active.every(c=>c.origin==="external")?"Оба процесса запущены вне этой панели.":
      count?active.map(c=>c.origin==="managed"?c.selected:c.name+" запущен отдельно").join(" · "):
      installed?"Можно запустить сохранённый профиль.":"Установи zapret или TG WS Proxy, чтобы начать.";
    const cards=[["YouTube","yt","play"],["Discord","ds","game"],["Telegram","tg","tg"]].map(([name,cls,symbol])=>{
      const r=s.readings.find(row=>row.service===name);
      return `<article class="service-card"><div class="service-name"><span class="service-icon ${cls}">${icon(symbol)}</span>${name}</div>
        <div class="measure">${r?.ms!=null?`${esc(r.ms)} <small>мс</small>`:"—"}</div>
        ${r?`<details data-service="${name}"${ui.expanded.has(name)?" open":""}><summary>${esc(r.method)}</summary>${r.details.map(d=>`<div class="detail">${esc(d)}</div>`).join("")}</details>`:`<div class="await">${s.probing?"Измеряем…":"Ещё нет замера"}</div>`}</article>`;
    }).join("");
    return `<section class="hero"><div><div class="hero-label"><span class="lamp ${count?"on":""}"></span>Компоненты</div>
      <h2>${count||installed?headline:"Готово к установке"}</h2><p>${esc(hint)}</p>${button("navigate",installed||count?"Управление компонентами":"Установить компоненты",{small:true,value:"components",symbol:"controls"})}</div>
      <div class="dial running-${count}" aria-label="Активны ${count} из 2"><div class="dial-core"><div class="dial-value">${count}<small> / 2</small></div><small>АКТИВНО</small></div></div></section>
      <div class="modules">${s.components.map(c=>`<button class="module-mini" data-action="navigate" data-value="components">${emblem(c)}<span><strong>${esc(c.name)}</strong><small>${esc(state(c))}</small></span><i class="icon arrow">&#xE76C;</i></button>`).join("")}</div>
      ${section("Связь с сервисами",`<small>${s.probing?"Идёт проверка":ui.measuredAt?"Обновлено в "+esc(ui.measuredAt):""}</small>`)}<div class="services">${cards}</div>
      ${section("Журнал",button("journal","Все записи",{small:true,ghost:true}))}${logs(s.journal,4)}`;
  }
  function components(s,ui){
    const cards=s.components.map(c=>{
      const other=c.origin==="external"||c.origin==="unknown", own=c.origin==="managed", busy=!!s.active;
      const selected=ui.picks[c.id]||c.selected;
      return `<article class="module-card">
        <div class="panel-head"><div class="component-label">${emblem(c)}<div><h2>${esc(c.name)}</h2><span class="sub">${esc(c.version||"Flowseal")}</span></div></div><span class="status"><span class="lamp ${running(c)?"on":""}"></span>${esc(state(c))}</span></div>
        ${c.installed?`
          <label class="form-label" for="select-${c.id}">${c.id==="zapret"?"Стратегия":"Профиль"}</label><select id="select-${c.id}" data-pick="${c.id}">${options(c.options,selected)}</select>
          <div class="actions">${button("apply",own?"Применить":"Запустить",{primary:true,symbol:"play",id:c.id,disabled:other||busy||!c.options.length})}
          ${button("stop","Остановить",{symbol:"stop",id:c.id,disabled:!own||busy})}</div>
          <div class="actions">
            ${button("test","Проверить профили",{small:true,id:c.id,disabled:other||busy})}
            <span class="actions">${button("auto","Автовыбор и запуск",{small:true,id:c.id,disabled:other||busy})}
            ${c.id==="telegram"?button("connect","Подключить Telegram",{small:true,symbol:"tg"}):""}</span>
          </div>
          <div class="dangerzone actions">${button("install","Обновить",{small:true,id:c.id,disabled:busy})}${button("folder","Папка",{small:true,id:c.id,value:c.id})}${button("remove","Удалить",{small:true,danger:true,id:c.id,disabled:busy})}</div>
        `:`<p class="help">${c.id==="zapret"?"Конфиги Flowseal для YouTube, Discord и других сервисов.":"Локальный MTProto-прокси для Telegram."}</p>
          <div class="actions content-group">${button("install","Скачать и установить",{id:c.id,primary:true,symbol:"download",disabled:busy})}
          ${c.legacy?button("import","Импорт из 2.x",{id:c.id,disabled:busy}):""}</div>`}
        ${s.updates[c.id==="zapret"?"Zapret":"TG"]?`<p class="help">Доступна версия ${esc(s.updates[c.id==="zapret"?"Zapret":"TG"])}</p>`:""}
      </article>`;
    }).join("");
    return `<div class="cols">${cards}</div>${section("Проверка и обслуживание")}
      <div class="panel"><div class="panel-head"><h3>Диагностика Windows</h3>${button("diagnose","Проверить",{symbol:"diag"})}</div><p class="help">Состояние компонентов, системных служб и прокси Windows.</p>
      <details class="maintenance content-group"><summary>Сетевые параметры</summary><div class="actions">${button("hosts","Обновить hosts",{small:true})}${button("timestamps","Включить TCP timestamps",{small:true})}</div></details></div>
      ${section("Журнал операций",button("journal","Все записи",{small:true,ghost:true}))}${logs(s.journal,5)}`;
  }
  function field(label,id,control){return `<div><label class="form-label" for="${id}">${label}</label>${control}</div>`;}
  function filters(s,ui){
    const c=s.components.find(x=>x.id==="zapret");
    if(!c.installed)return `<section class="panel"><div class="panel-head"><h2>Списки и фильтры zapret</h2>${emblem(c)}</div><p>Для настройки нужен пакет Flowseal в папке этой установки.</p><div class="actions content-group">${button("navigate","Перейти к установке",{value:"components",primary:true})}</div></section>`;
    const p=ui.portDraft||s.ports||{mode:"disabled",tcp:"1024-65535",udp:"1024-65535"}, cur=ui.list?.name||s.lists[0];
    return `<section class="panel"><h2>Игровой фильтр и IPSet</h2><div class="fields">
      ${field("Игровой фильтр","port-mode",`<select id="port-mode">${options([["disabled","Выключен"],["tcp","Только TCP"],["udp","Только UDP"],["all","TCP + UDP"]],p.mode)}</select>`)}
      ${field("IPSet","ip-mode",`<select id="ip-mode">${options([["none","Выключен"],["loaded","По списку"],["any","Все IP"]],ui.portDraft?.ipMode||s.ipMode)}</select>`)}
      ${field("Порты TCP","tcp",`<input id="tcp" value="${esc(p.tcp)}">`)}${field("Порты UDP","udp",`<input id="udp" value="${esc(p.udp)}">`)}</div>
      ${button("filters","Применить фильтры",{primary:true})}</section>
      <section class="panel"><div class="panel-head"><h2>Списки адресов</h2>${button("folder","Папка",{value:"lists",small:true,symbol:"folder"})}</div>
      <label class="form-label" for="list-name">Файл</label><select id="list-name">${options(s.lists,cur)}</select>
      <div class="row content-group"><label class="form-label" for="list-content">${ui.list?.inactive?"Резервный список для режима «По списку»":"Домены или адреса, по одному в строке"}</label></div>
      <textarea id="list-content" spellcheck="false" ${ui.list?"":"readonly"} placeholder="Открой список для редактирования">${esc(ui.list?.text||"")}</textarea>
      <div class="actions content-group">${button("readList","Открыть")}${button("saveList","Сохранить",{primary:true,disabled:!ui.list})}${button("ips","Обновить IPSet")}</div></section>
      ${s.samples.length?`<section class="panel"><h2>Шаблоны UDP</h2><div class="fields">${field("Назначение","sample-type",'<select id="sample-type"><option value="discord">Discord UDP</option><option value="game">Игровой UDP</option></select>')}${field("Шаблон пакета","sample-name",`<select id="sample-name">${options(s.samples,s.samples[0])}</select>`)}</div>${button("sample","Применить шаблон")}</section>`:""}`;
  }
  function toggle(key,label,checked,sub="",disabled=false){return `<label class="setting"><span>${label}${sub?`<small>${sub}</small>`:""}</span><span class="toggle"><input type="checkbox" data-setting="${key}" ${checked?"checked":""} ${disabled?"disabled":""}><span></span></span></label>`;}
  function settings(s){
    const t=s.settings,tg=s.components.find(x=>x.id==="telegram");
    return `<section class="panel"><div class="panel-head"><h2>Расположение файлов</h2>${button("folder","Открыть папку",{value:"root",symbol:"folder",small:true})}</div><code class="path">${esc(s.root)}</code>
      <p class="help content-group">Компоненты, настройки, списки, журнал и кеш WebView2 находятся в <strong>zapretGUI-data</strong> рядом с приложением.</p></section>
      <section class="panel"><h2 class="subhead">Запуск и трей</h2>
      ${toggle("login","Автозапуск при входе в Windows",t.login,"Планировщик запускает панель сразу при входе с фоновым приоритетом.")}
      ${toggle("login_zapret","Запускать zapret при входе",t.login_zapret,"Для драйвера Windows может запросить права администратора.",!t.login)}
      ${toggle("login_telegram","Запускать TG WS Proxy при входе",t.login_telegram,"",!t.login)}
      ${toggle("login_hidden","При входе открывать в трее",t.login_hidden,"",!t.login)}
      ${toggle("tray","Закрывать окно в трей",t.tray,"Полный выход доступен в меню значка.")}
      ${toggle("autocheck","Автопроверка конфигурации",t.autocheck,"Раз в 15 минут для zapret, запущенного этой панелью.")}</section>
      <section class="panel"><div class="panel-head"><h2>Telegram</h2><span class="pill ${running(tg)?"good":""}">${esc(state(tg))}</span></div><div class="actions">
      ${button("copyLink","Скопировать ссылку",{symbol:"copy",disabled:!tg.installed})}${button("proxy","Порт и ключ",{disabled:!tg.installed})}</div></section>
      <section class="panel"><div class="panel-head"><h2>Приложение</h2><span class="pill">${esc(s.version)} · x64</span></div><div class="actions">
      ${button("panelUpdate","Проверить обновление")}${s.admin?"":button("elevate","Запустить с правами администратора",{symbol:"shield"})}${button("quit","Полный выход",{ghost:true})}</div></section>`;
  }
  window.V={esc,icon,button,titles,logs,views:{status,components,filters,settings}};
})();
