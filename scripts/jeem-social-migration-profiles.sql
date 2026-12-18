-- Migration: Friend profiles (musical showcase), sequential user codes (#0/#1/...),
-- community nickname moderation, showcase URL SSRF/CSRF validation, and performance indexes.
-- Safe to run on an existing Jeem Supabase database in any order (idempotent).

-- ============================================================================
-- 1. Nickname normalization, moderation & showcase URL safety helpers
-- ============================================================================
create or replace function jeem.clean_nick(raw text) returns text
language sql immutable set search_path = '' as $$
  select btrim(
    regexp_replace(
      normalize(coalesce(raw, ''), NFC),
      '[ \t\u00a0\u2000-\u200a\u202f\u205f\u3000]+',
      ' ',
      'g'
    ),
    ' '
  )
$$;

create or replace function jeem.nick_issue(raw text) returns text
language plpgsql immutable set search_path = '' as $$
declare
  s text;
  len integer;
  low text;
  dom_low text;
  ru_str text;
  en_str text;
  ru_alpha text;
  en_alpha text;
  ru_words text;
  en_words text;
  ru_compact text;
  en_compact text;
  ru_toks text[];
  en_toks text[];
  raw_tok text;
  tok text;
  t1 text;
  t2 text;
  raw_joined text;
  joined text;
  j1 text;
  j2 text;
  n integer;
  i integer;
  k integer;
begin
  s := jeem.clean_nick(raw);
  len := char_length(s);
  if len < 2 or len > 32 then
    return 'nick_length';
  end if;

  if s ~ '[\u0001-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\u2800\u3164\ufeff\uffa0\ufff0-\uffff\U000e0000-\U000e01ef]' then
    return 'nick_chars';
  end if;

  if s ~ '[\u0483-\u0489\u20d0-\u20ff]'
    or s ~ '[\u0300-\u036f\u1ab0-\u1aff\u1dc0-\u1dff\ufe20-\ufe2f]{2,}'
    or char_length(regexp_replace(s, '[^\u0300-\u036f\u1ab0-\u1aff\u1dc0-\u1dff\ufe20-\ufe2f]', '', 'g')) > 2 then
    return 'nick_chars';
  end if;

  if s !~ '[[:alnum:]А-Яа-яЁёІіЇїЄєҐґЎў\u00c0-\u024f\u0400-\u052f\u3040-\u30ff\u4e00-\u9fff\uac00-\ud7af]'
    or s ~ '[^[:alnum:]А-Яа-яЁёІіЇїЄєҐґЎў\u00c0-\u024f\u0400-\u052f\u3040-\u30ff\u4e00-\u9fff\uac00-\ud7af]{6,}' then
    return 'nick_chars';
  end if;

  low := replace(lower(s), 'ё', 'е');
  dom_low := translate(low, 'авекмнорстух', 'abekmhopctyx');

  if low ~ '(https?://|ftp://|tg://|www\.)'
    or dom_low ~ '[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}'
    or dom_low ~ '(^|[^a-zа-я0-9])(t\s*\.\s*me|telegram\s*\.\s*(me|org)|discord\s*\.\s*(gg|com)|discordapp\s*\.\s*com|vk\s*\.\s*(com|ru|cc|me)|tiktok\s*\.\s*com|youtu\s*\.\s*be|youtube\s*\.\s*com|twitch\s*\.\s*tv|instagram\s*\.\s*com|onlyfans\s*\.\s*com|pornhub\s*\.\s*com|xvideos\s*\.\s*com|bit\s*\.\s*ly|cutt\s*\.\s*ly|tinyurl\s*\.\s*com)($|[^a-zа-я0-9])'
    or low ~ '(^|[^a-zа-я0-9])(tg|тг|телеграм|telegram|discord|дискорд)\s*[:=-]?\s*@[a-z0-9_]{3,}'
    or dom_low ~ '[a-z0-9-]{2,}\.(com|ru|net|org|io|gg|xyz|online|site|store|shop|club|info|biz|su|ua|kz|by|app|dev|link|click|top|bet|casino|porn|xxx)($|[^a-zа-я0-9])'
    or low ~ '[a-zа-я0-9-]{2,}\.(рф|ру|ком|нет|орг)($|[^a-zа-я0-9])' then
    return 'nick_link';
  end if;

  ru_alpha := translate(low, 'abcehikmoptxyz@!', 'абсеникмортхузаи');
  en_alpha := translate(low, 'абвеікмнорстух@$!', 'abbeikmhopctyxasi');
  ru_str := translate(ru_alpha, '01346', 'оизчб');
  en_str := translate(en_alpha, '01345678', 'oieasbtb');

  ru_words := btrim(regexp_replace(ru_alpha, '[^а-я0-9]+', ' ', 'g'), ' ');
  en_words := btrim(regexp_replace(en_alpha, '[^a-z0-9]+', ' ', 'g'), ' ');
  ru_compact := regexp_replace(ru_str, '[^а-я0-9]+', '', 'g');
  en_compact := regexp_replace(en_str, '[^a-z0-9]+', '', 'g');

  if low ~ '^user\s*#\s*[0-9]+$'
    or low ~ '(\[|\(|<)\s*(mod|мод|staff|dev)\s*(\]|\)|>)'
    or en_words ~ '^(jeem|support|tech ?support|system|root|console|automod|moderator|moder|admin|administrator|sysadmin|devsize)[0-9]*$'
    or en_words ~ '(^| )(admin|administrator|sysadmin|moder|moderator|modteam|techsupport|devsize)[0-9]*($| )'
    or en_words ~ '(^| )jeem (official|admin|mod|moderator|support|team|staff|bot|dev|owner|system|verified|music|player|app|community)($| )'
    or en_words ~ '(^| )(official|admin|mod|moderator|support|team|staff|verified) jeem($| )'
    or btrim(regexp_replace(en_str, '[^a-z0-9]+', ' ', 'g'), ' ') ~ '(^| )(admin|administrator|sysadmin|moder|moderator|modteam|techsupport|devsize)$'
    or en_compact ~ '^(jeem|admin|administrator|moderator|devsize|techsupport)(official|team|bot|staff|support)?[0-9]*$'
    or ru_words ~ '^(джим|поддержка|тех ?поддержка|саппорт|система|админ|администратор|модер|модератор|разработчик)[0-9]*$'
    or ru_words ~ '(^| )(админ|администратор|модер|модератор|техподдержка|саппорт)[0-9]*($| )'
    or ru_words ~ '(^| )джим (официальный|админ|модератор|поддержка|команда|бот)($| )'
    or btrim(regexp_replace(ru_str, '[^а-я0-9]+', ' ', 'g'), ' ') ~ '(^| )(админ|администратор|модер|модератор|техподдержка|саппорт)$'
    or ru_compact ~ '^(админ|администратор|модератор|техподдержка|джим)[0-9]*$' then
    return 'nick_reserved';
  end if;

  if low ~ '(^|[^0-9])1488($|[^0-9])'
    or ru_str ~ '(^|[^а-я])(х\*+[йяеи][а-я]*|п\*+зд[а-я]*|пи\*+д[а-я]*|бл\*+([дт][а-я]*)?|еб\*+[лтн][а-я]*|с\*+к[аиу])($|[^а-я])'
    or en_str ~ '(^|[^a-z])(f\*+ck[a-z]*|sh\*+t(s|ty|head)?|b\*+tch(es)?|c\*+nts?|n\*+gg(er|a)s?|p\*+zd[a-z]*)($|[^a-z])' then
    return 'nick_profane';
  end if;

  select coalesce(array_agg(x), array[]::text[]) into ru_toks
  from regexp_split_to_table(ru_alpha, '[^а-я0-9]+') as x
  where x <> '';

  n := coalesce(array_length(ru_toks, 1), 0);
  for i in 1..n loop
    raw_tok := ru_toks[i];
    if raw_tok !~ '^[0-9]+$' then
      tok := translate(raw_tok, '01346', 'оизчб');
      t2 := regexp_replace(tok, '(.)\1{2,}', '\1\1', 'g');
      t1 := regexp_replace(tok, '(.)\1+', '\1', 'g');
      if t1 ~ '(пизд|хуесос|хуйл|долбоеб|уеб(ок|ан|ищ)|еблан|ебанат|ебану|гандон|гондон|залуп|шлюх|муд(ак|ач|ил)|шалав|проститут|мандовош|спизд|распизд)'
        or (t1 ~ 'пид(ор|ар)' and t1 !~ 'скипидар')
        or t1 ~ '^((на|по|о|а|об|от|за|до|ни|не)?ху(й|я|е|и|л[ие])|бля([дт]|дина|дство|ди|ть)?|(о|вы|про)?бля[дт].*|еб(а[лтнршк]|ну|лан|ло|льник|лы|уч|ущ|ут|ись|ите|ем|ешь|ет|ля|ня|ок|ки|ищ).*|еб(у|и|ал|ать|пт|т)|([вб]ы|до|за|на|объ?|отъ?|пере|подъ?|про|разъ?|съ|у)еб(а|ну|ок|ки|лан|ло|ищ|уч|ут|ет|ешь|ись|ыва|л|$).*|себа(ть|л).*|пздц|сук(а|и|ой|у)|суч(ка|ки|ар|еныш).*|пид(ор|ар|р).*|пед(ик|рил).*|манд(а|у|ой|е)|дроч(ер|ун|ить|ил).*|сперм.*|минет|елда|анал|гитлер|свастик.*|нигер(ы|ов)?)$'
        or t2 ~ '^ниг+ер(ы|ов)?$' then
        return 'nick_profane';
      end if;
    end if;

    raw_joined := raw_tok;
    for k in (i + 1)..n loop
      raw_joined := raw_joined || ru_toks[k];
      if raw_joined !~ '^[0-9]+$' then
        joined := translate(raw_joined, '01346', 'оизчб');
        j1 := regexp_replace(joined, '(.)\1+', '\1', 'g');
        j2 := regexp_replace(joined, '(.)\1{2,}', '\1\1', 'g');
        if j1 ~ '^(пизд|хуесос|хуйл|долбоеб|уеб(ок|ан|ищ)|еблан|ебанат|ебану|пид(ор|ар|р)|гандон|гондон|залуп|шлюх|муд(ак|ач|ил)|шалав|проститут|мандовош|спизд|распизд)'
          or j1 ~ '^((на|по|о|а|об|от|за|до|ни|не)?ху(й|я|е|и|л[ие])|бля([дт]|дина|дство|ди|ть)?|(о|вы|про)?бля[дт].*|еб(а[лтнршк]|ну|лан|ло|льник|лы|уч|ущ|ут|ись|ите|ем|ешь|ет|ля|ня|ок|ки|ищ).*|еб(у|и|ал|ать|пт|т)|([вб]ы|до|за|на|объ?|отъ?|пере|подъ?|про|разъ?|съ|у)еб(а|ну|ок|ки|лан|ло|ищ|уч|ут|ет|ешь|ись|ыва|л|$).*|себа(ть|л).*|пздц|сук(а|и|ой|у)|суч(ка|ки|ар|еныш).*|пед(ик|рил).*|манд(а|у|ой|е)|дроч(ер|ун|ить|ил).*|сперм.*|минет|елда|анал|гитлер|свастик.*|нигер(ы|ов)?)$'
          or j2 ~ '^ниг+ер(ы|ов)?$' then
          return 'nick_profane';
        end if;
      end if;
    end loop;
  end loop;

  select coalesce(array_agg(x), array[]::text[]) into en_toks
  from regexp_split_to_table(en_alpha, '[^a-z0-9]+') as x
  where x <> '';

  n := coalesce(array_length(en_toks, 1), 0);
  for i in 1..n loop
    raw_tok := en_toks[i];
    if raw_tok !~ '^[0-9]+$' then
      tok := translate(raw_tok, '01345678', 'oieasbtb');
      t2 := regexp_replace(tok, '(.)\1{2,}', '\1\1', 'g');
      t1 := regexp_replace(tok, '(.)\1+', '\1', 'g');
      if t2 ~ '(ni{1,2}gg+(er|a)|fagg+ot|asshole|arsehole|jackass|dumbass|bullshit|dipshit|shithead|pussy)'
        or t2 ~ '^(ass|asses|fags?|pussies|tits|titties|coon|coons)$'
        or t1 ~ '(fuck|fvck|phuck|bitch|biatch|whore|dickhead|cocksuck|blowjob|handjob|cumshot|pornhub|xvideos|pizd|huesos|khuesos|huilo|dolboeb|uebok|ueban|eblan|ebanat|ebanut|pidor|pidaras|gandon|gondon|zalup|mudak|mudil|shluh|shlyuh|shalav)'
        or t1 ~ '^(fuk(er|in|ing)?|fck(er|ing)?|btch|cunts?|shits?|shit(y|er|ing)|dicks?|cocks?|sluts?|tit|cum|cuming|penis|vagina|rapist|rape|kikes?|chinks?|retards?|hitler|nazi|swastika|(na|po|o|a)?(huy|hui|xuy|xui|khuy|khui)(nya|lo)?|blya([dt]|dina|dstvo)?|(vy|do|za|na|ot|pro|raz|s|u)?eb(al|at|alo|lo|lya)|suk(a|oy)|cyk[ai]|suchk[ai]|pedik)$' then
        return 'nick_profane';
      end if;
    end if;

    raw_joined := raw_tok;
    for k in (i + 1)..n loop
      raw_joined := raw_joined || en_toks[k];
      if raw_joined !~ '^[0-9]+$' then
        joined := translate(raw_joined, '01345678', 'oieasbtb');
        j2 := regexp_replace(joined, '(.)\1{2,}', '\1\1', 'g');
        j1 := regexp_replace(joined, '(.)\1+', '\1', 'g');
        if j2 ~ '^(ni{1,2}gg+(er|a)|fagg+ot|asshole|arsehole|jackass|dumbass|bullshit|dipshit|shithead|pussy)'
          or j2 ~ '^(ass|asses|fags?|pussies|tits|titties|coon|coons)$'
          or j1 ~ '^(fuck|fvck|phuck|bitch|biatch|whore|dickhead|cocksuck|blowjob|handjob|cumshot|pornhub|xvideos|pizd|huesos|khuesos|huilo|dolboeb|uebok|ueban|eblan|ebanat|ebanut|pidor|pidaras|gandon|gondon|zalup|mudak|mudil|shluh|shlyuh|shalav)'
          or j1 ~ '^(fuk(er|in|ing)?|fck(er|ing)?|btch|cunts?|shits?|shit(y|er|ing)|dicks?|cocks?|sluts?|tit|cum|cuming|penis|vagina|rapist|rape|kikes?|chinks?|retards?|hitler|nazi|swastika|(na|po|o|a)?(huy|hui|xuy|xui|khuy|khui)(nya|lo)?|blya([dt]|dina|dstvo)?|(vy|do|za|na|ot|pro|raz|s|u)?eb(al|at|alo|lo|lya)|suk(a|oy)|cyk[ai]|suchk[ai]|pedik)$' then
          return 'nick_profane';
        end if;
      end if;
    end loop;
  end loop;

  return null;
end $$;

create or replace function jeem.showcase_url_safe(raw text) returns boolean
language plpgsql immutable set search_path = '' as $$
declare
  s text;
  rest text;
  authority text;
  host text;
  port_str text;
  parts text[];
  tld text;
  o1 integer;
  o2 integer;
  o3 integer;
  o4 integer;
begin
  s := btrim(coalesce(raw, ''));
  if s = '' then
    return true;
  end if;
  if char_length(s) > 2048 or s ~ '[\u0000-\u0020\u007f\\]' then
    return false;
  end if;
  if lower(left(s, 8)) <> 'https://' then
    return false;
  end if;

  rest := substr(s, 9);
  authority := split_part(split_part(split_part(rest, '/', 1), '?', 1), '#', 1);
  if authority = '' or strpos(authority, '@') > 0 then
    return false;
  end if;

  if left(authority, 1) = '[' or strpos(authority, '[') > 0 or strpos(authority, ']') > 0 then
    return false;
  end if;

  if strpos(authority, ':') > 0 then
    host := lower(split_part(authority, ':', 1));
    port_str := substr(authority, strpos(authority, ':') + 1);
    if port_str !~ '^[0-9]{1,5}$' or port_str::integer < 1 or port_str::integer > 65535 then
      return false;
    end if;
  else
    host := lower(authority);
  end if;

  host := rtrim(host, '.');
  if host = '' or strpos(host, '.') = 0 then
    return false;
  end if;

  if host = 'localhost'
    or host ~ '\.(localhost|local|internal|lan|home\.arpa)$'
    or host !~ '^[a-z0-9.-]+$'
    or strpos(host, '..') > 0 then
    return false;
  end if;

  parts := string_to_array(host, '.');
  tld := parts[array_length(parts, 1)];

  if host ~ '^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$' and array_length(parts, 1) = 4 then
    if (char_length(parts[1]) > 1 and left(parts[1], 1) = '0')
      or (char_length(parts[2]) > 1 and left(parts[2], 1) = '0')
      or (char_length(parts[3]) > 1 and left(parts[3], 1) = '0')
      or (char_length(parts[4]) > 1 and left(parts[4], 1) = '0')
      or char_length(parts[1]) > 3 or char_length(parts[2]) > 3
      or char_length(parts[3]) > 3 or char_length(parts[4]) > 3 then
      return false;
    end if;
    o1 := parts[1]::integer;
    o2 := parts[2]::integer;
    o3 := parts[3]::integer;
    o4 := parts[4]::integer;
    if o1 > 255 or o2 > 255 or o3 > 255 or o4 > 255 then
      return false;
    end if;
    if o1 = 0
      or o1 = 10
      or o1 = 127
      or (o1 = 100 and o2 between 64 and 127)
      or (o1 = 169 and o2 = 254)
      or (o1 = 172 and o2 between 16 and 31)
      or (o1 = 192 and o2 = 168)
      or (o1 = 198 and o2 in (18, 19))
      or o1 >= 224 then
      return false;
    end if;
    return true;
  end if;

  if tld !~ '^[a-z]{2,24}$' and tld !~ '^xn--[a-z0-9-]{2,59}$' then
    return false;
  end if;

  return true;
end $$;

create or replace function jeem.showcase_node_safe(node jsonb, key_name text, depth integer default 0) returns boolean
language plpgsql immutable set search_path = '' as $$
declare
  kv record;
  elem jsonb;
  ty text;
  val text;
  is_url_key boolean;
begin
  if depth > 8 then
    return false;
  end if;
  if node is null then
    return true;
  end if;

  ty := jsonb_typeof(node);
  is_url_key := coalesce(key_name, '') in (
    'url','cover','thumbnail','thumb','image','img','avatar','artwork','art',
    'picture','pic','icon','src','href','link','uri'
  );

  if ty = 'object' then
    if is_url_key then
      return false;
    end if;
    for kv in select key, value from jsonb_each(node) loop
      if not jeem.showcase_node_safe(kv.value, lower(kv.key), depth + 1) then
        return false;
      end if;
    end loop;
    return true;
  elsif ty = 'array' then
    for elem in select value from jsonb_array_elements(node) loop
      if not jeem.showcase_node_safe(elem, key_name, depth + 1) then
        return false;
      end if;
    end loop;
    return true;
  elsif ty = 'string' then
    val := node #>> '{}';
    if is_url_key then
      return jeem.showcase_url_safe(val);
    end if;
    if btrim(val) ~* '^(https?:|ftp:|file:|javascript:|vbscript:|data:|ws:|wss:|blob:|//|/api/|/__)' then
      return jeem.showcase_url_safe(val);
    end if;
    return true;
  elsif ty = 'null' then
    return true;
  else
    return not is_url_key;
  end if;
end $$;

create or replace function jeem.clean_showcase(raw jsonb) returns jsonb
language plpgsql immutable set search_path = '' as $$
begin
  if raw is null
    or jsonb_typeof(raw) <> 'object'
    or octet_length(raw::text) > 12000
    or strpos(raw::text, '\u0000') > 0 then
    raise exception 'invalid';
  end if;
  if not jeem.showcase_node_safe(raw, null, 0) then
    raise exception 'invalid_url';
  end if;
  return raw;
end $$;

revoke all on function jeem.clean_nick(text) from public;
revoke all on function jeem.nick_issue(text) from public;
revoke all on function jeem.showcase_url_safe(text) from public;
revoke all on function jeem.showcase_node_safe(jsonb, text, integer) from public;
revoke all on function jeem.clean_showcase(jsonb) from public;

-- ============================================================================
-- 2. Columns, sequential friend codes & constraints on jeem.people
-- ============================================================================
create sequence if not exists jeem.people_code_seq as bigint minvalue 0 start with 0;
alter sequence jeem.people_code_seq minvalue 0;
revoke all on sequence jeem.people_code_seq from public, anon, authenticated;

alter table jeem.people drop constraint if exists people_nick_check;
alter table jeem.people drop constraint if exists people_nick_valid;
alter table jeem.people drop constraint if exists people_showcase_size;
alter table jeem.people drop constraint if exists people_banner_valid;

alter table jeem.people
  add column if not exists code bigint,
  add column if not exists banner text not null default '',
  add column if not exists share_profile boolean not null default false,
  add column if not exists showcase jsonb not null default '{}'::jsonb,
  add column if not exists showcase_at timestamptz;

update jeem.people
set banner = ''
where length(banner) > 65536
   or (banner <> '' and banner !~ '^data:image/(jpeg|webp);base64,[a-zA-Z0-9+/=]+$');

alter table jeem.people
  add constraint people_banner_valid
  check (
    length(banner) <= 65536
    and (banner = '' or banner ~ '^data:image/(jpeg|webp);base64,[a-zA-Z0-9+/=]+$')
  );

alter table jeem.people
  alter column code set default nextval('jeem.people_code_seq');

do $$
declare
  owner_uuid uuid;
  second_uuid uuid;
  max_pos bigint;
begin
  select id into owner_uuid
  from jeem.people
  where id::text like 'c1345250%'
  order by checkpoint asc, id asc
  limit 1;

  select id into second_uuid
  from jeem.people
  where id::text like 'a28a6050%'
    and (owner_uuid is null or id <> owner_uuid)
  order by checkpoint asc, id asc
  limit 1;

  if owner_uuid is not null then
    update jeem.people set code = null where code = 0 and id <> owner_uuid;
    if exists (select 1 from jeem.people where id = owner_uuid and code is distinct from 0) then
      update jeem.people set code = null where id = owner_uuid;
      update jeem.people set code = 0 where id = owner_uuid;
    end if;
  end if;

  if second_uuid is not null then
    update jeem.people set code = null where code = 1 and id <> second_uuid;
    if exists (select 1 from jeem.people where id = second_uuid and code is distinct from 1) then
      update jeem.people set code = null where id = second_uuid;
      update jeem.people set code = 1 where id = second_uuid;
    end if;
  end if;

  select coalesce(max(code) filter (where code >= 0), -1) into max_pos from jeem.people;

  with numbered as (
    select id, (max_pos + row_number() over (
      order by (id::text like 'af54248e%') desc, checkpoint asc, id asc
    )) as next_code
    from jeem.people
    where code is null
  )
  update jeem.people p
  set code = n.next_code
  from numbered n
  where p.id = n.id;

  select max(code) into max_pos from jeem.people;
  if max_pos is null then
    perform pg_catalog.setval('jeem.people_code_seq', 0, false);
  else
    perform pg_catalog.setval('jeem.people_code_seq', max_pos, true);
  end if;
end $$;

alter table jeem.people
  alter column code set not null;

do $$
begin
  alter table jeem.people
    add constraint people_code_nonneg check (code >= 0);
exception
  when duplicate_object then null;
end $$;

update jeem.people
set showcase = '{}'::jsonb
where jsonb_typeof(showcase) <> 'object'
   or octet_length(showcase::text) > 12000
   or not jeem.showcase_node_safe(showcase, null, 0);

do $$
begin
  alter table jeem.people
    add constraint people_showcase_size
    check (
      jsonb_typeof(showcase) = 'object'
      and octet_length(showcase::text) <= 12000
      and jeem.showcase_node_safe(showcase, null, 0)
    );
exception
  when duplicate_object then null;
end $$;

update jeem.people
set nick = jeem.clean_nick(nick)
where nick is distinct from jeem.clean_nick(nick)
  and (
    jeem.nick_issue(jeem.clean_nick(nick)) is null
    or jeem.clean_nick(nick) ~ '^[[:alnum:]А-Яа-яЁёІіЇїЄєҐґЎў\u00c0-\u024f\u0400-\u052f\u3040-\u30ff\u4e00-\u9fff\uac00-\ud7af]$'
  );

update jeem.people
set nick = 'User #' || code::text
where nick <> ('User #' || code::text)
  and not (nick = jeem.clean_nick(nick) and nick ~ '^[[:alnum:]А-Яа-яЁёІіЇїЄєҐґЎў\u00c0-\u024f\u0400-\u052f\u3040-\u30ff\u4e00-\u9fff\uac00-\ud7af]$')
  and (jeem.nick_issue(nick) is not null or nick ~ '^User #[0-9a-f]{8}$');

alter table jeem.people
  add constraint people_nick_valid
  check (
    nick = ('User #' || code::text)
    or (nick = jeem.clean_nick(nick) and nick ~ '^[[:alnum:]А-Яа-яЁёІіЇїЄєҐґЎў\u00c0-\u024f\u0400-\u052f\u3040-\u30ff\u4e00-\u9fff\uac00-\ud7af]$')
    or (nick = jeem.clean_nick(nick) and jeem.nick_issue(nick) is null)
  );

-- ============================================================================
-- 3. Indexes (including case-insensitive nick lookup)
-- ============================================================================
create unique index if not exists people_code_key on jeem.people(code);

create index if not exists people_nick_lower_idx
  on jeem.people (lower(nick));

create index if not exists people_ranked_top
  on jeem.people(seconds desc, plays desc, id)
  where ranked and seconds > 0;

create index if not exists months_period_top
  on jeem.months(period, seconds desc, plays desc, person)
  where seconds > 0;

-- ============================================================================
-- 4. Unified RPC dispatcher (nick moderation + #code search + safe showcase)
-- ============================================================================
create or replace function jeem.dispatch(token text, action text, args jsonb) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  me jeem.people;
  target jeem.people;
  peer uuid;
  hashed bytea;
  result jsonb;
  delta integer;
  count_delta integer;
  period_start date := date_trunc('month',now() at time zone 'UTC')::date;
  rel text;
  m_sec bigint := 0;
  m_plays bigint := 0;
  all_place bigint;
  month_place bigint;
  friends_cnt bigint := 0;
  cleaned_nick text;
  cleaned_showcase jsonb;
  issue text;
  q text;
  q_clean text;
  q_code bigint;
begin
  if token is null
    or token !~ '^[0-9a-f]{64}$'
    or args is null
    or octet_length(args::text) > 96000
    or strpos(args::text, '\u0000') > 0 then
    raise exception 'invalid';
  end if;
  hashed := sha256(convert_to(token,'UTF8'));

  if action='create' then
    cleaned_nick := jeem.clean_nick(args->>'nick');
    issue := jeem.nick_issue(cleaned_nick);
    if issue is not null then raise exception '%', issue; end if;
    insert into jeem.people(secret,nick,avatar,banner) values(hashed,cleaned_nick,coalesce(args->>'avatar',''),coalesce(args->>'banner',''));
  end if;

  select * into me from jeem.people where secret=hashed for no key update;
  if me.id is null then raise exception 'unknown_key'; end if;

  if action='profile' then
    cleaned_nick := jeem.clean_nick(coalesce(args->>'nick', me.nick));
    if cleaned_nick is distinct from me.nick then
      issue := jeem.nick_issue(cleaned_nick);
      if issue is not null then raise exception '%', issue; end if;
    end if;
    update jeem.people set
      nick=cleaned_nick,
      avatar=coalesce(args->>'avatar',avatar),
      banner=coalesce(args->>'banner',banner),
      ranked=coalesce((args->>'ranked')::boolean, ranked),
      share_profile=coalesce((args->>'share_profile')::boolean, share_profile),
      showcase=case when coalesce((args->>'share_profile')::boolean, share_profile) then showcase else '{}'::jsonb end,
      checkpoint=case when ranked then checkpoint else now() end
    where id=me.id returning * into me;
  end if;

  if action in ('create','me','profile') then
    return jsonb_build_object(
      'id',me.id,
      'code',me.code,
      'nick',me.nick,
      'avatar',me.avatar,
      'banner',me.banner,
      'ranked',me.ranked,
      'share_profile',me.share_profile
    );

  elsif action='listen' then
    if not me.ranked then return jsonb_build_object('ranked',false); end if;
    delta:=least(120,greatest(0,coalesce((args->>'seconds')::integer,0)),floor(extract(epoch from now()-me.checkpoint))::integer);
    count_delta:=least(greatest(0,coalesce((args->>'plays')::integer,0)),greatest(0,((me.seconds+delta)/30-me.plays)::integer),4);
    update jeem.people set seconds=seconds+delta, plays=plays+count_delta,checkpoint=now() where id=me.id;
    insert into jeem.months values(me.id,period_start,delta,count_delta)
      on conflict(person,period) do update set seconds=jeem.months.seconds+delta,plays=jeem.months.plays+count_delta;
    return jsonb_build_object('ranked',true);

  elsif action in ('showcase','set_showcase') then
    if not me.share_profile then return jsonb_build_object('share_profile',false); end if;
    if me.showcase_at is not null and me.showcase_at > now() - interval '30 seconds' then
      return jsonb_build_object('ok',true,'throttled',true);
    end if;
    cleaned_showcase := jeem.clean_showcase(coalesce(args->'data', args->'showcase'));
    update jeem.people set showcase=cleaned_showcase, showcase_at=now() where id=me.id;
    return jsonb_build_object('ok',true);

  elsif action='peer' then
    peer := (args->>'peer')::uuid;
    if peer is null then raise exception 'invalid'; end if;
    select * into target from jeem.people where id=peer;
    if target.id is null then raise exception 'not_found'; end if;

    if target.id = me.id then
      rel := 'self';
    else
      select case when l.accepted then 'friend' when l.sender=me.id then 'sent' else 'incoming' end
      into rel
      from jeem.links l
      where (l.sender=me.id and l.recipient=target.id) or (l.recipient=me.id and l.sender=target.id);
      rel := coalesce(rel, 'other');
    end if;

    select count(*) into friends_cnt
    from jeem.links l
    where l.accepted and (l.sender=target.id or l.recipient=target.id);

    if target.ranked or target.id = me.id then
      select coalesce(m.seconds,0), coalesce(m.plays,0) into m_sec, m_plays
      from jeem.months m where m.person=target.id and m.period=period_start;
    end if;

    if target.ranked and target.seconds > 0 then
      select count(*) + 1 into all_place
      from jeem.people p
      where p.ranked and p.seconds > 0
        and (p.seconds > target.seconds
          or (p.seconds = target.seconds and p.plays > target.plays)
          or (p.seconds = target.seconds and p.plays = target.plays and p.id < target.id));
    end if;

    if target.ranked and m_sec > 0 then
      select count(*) + 1 into month_place
      from jeem.months m
      join jeem.people p on p.id = m.person and p.ranked
      where m.period = period_start and m.seconds > 0
        and (m.seconds > m_sec
          or (m.seconds = m_sec and m.plays > m_plays)
          or (m.seconds = m_sec and m.plays = m_plays and m.person < target.id));
    end if;

    return jsonb_build_object(
      'id', target.id,
      'code', target.code,
      'nick', target.nick,
      'avatar', target.avatar,
      'banner', target.banner,
      'relation', rel,
      'ranked', target.ranked,
      'share_profile', target.share_profile,
      'friends_count', friends_cnt,
      'seconds', case when target.ranked or target.id = me.id then target.seconds else null end,
      'plays', case when target.ranked or target.id = me.id then target.plays else null end,
      'month_seconds', case when target.ranked or target.id = me.id then m_sec else null end,
      'month_plays', case when target.ranked or target.id = me.id then m_plays else null end,
      'place_all', all_place,
      'place_month', month_place,
      'showcase', case when target.share_profile and (rel in ('self','friend') or target.ranked) then target.showcase else null end,
      'showcase_at', case when target.share_profile and (rel in ('self','friend') or target.ranked) then target.showcase_at else null end
    );

  elsif action='top' then
    with totals as (
      select p.id,p.code,p.nick,p.avatar,case when args->>'period'='month' then m.seconds else p.seconds end seconds,
        case when args->>'period'='month' then m.plays else p.plays end plays
      from jeem.people p left join jeem.months m on m.person=p.id and m.period=period_start where p.ranked
    ), board as (select *,row_number() over(order by seconds desc,plays desc,id) place from totals where seconds>0)
    select jsonb_agg(b order by place) into result from board b where place<=30 or id=me.id;

  elsif action='friends' then
    select jsonb_agg(v) into result from (
      select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
        when l.recipient=me.id then 'incoming' else 'other' end relation
      from jeem.people p join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
      where p.id<>me.id
      order by p.nick,p.code
    ) v;

  elsif action='find' then
    q := btrim(coalesce(args->>'query', ''));
    q_clean := regexp_replace(lower(q), '^#\s*', '');
    if q ~ '^#\s*[0-9]{1,18}$' then
      q_code := q_clean::bigint;
      select jsonb_agg(v) into result from (
        select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
          when l.recipient=me.id then 'incoming' else 'other' end relation
        from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
        where p.id<>me.id and p.code=q_code
        limit 20
      ) v;
    elsif q ~ '^[0-9]{1,18}$' then
      q_code := q::bigint;
      select jsonb_agg(v) into result from (
        select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
          when l.recipient=me.id then 'incoming' else 'other' end relation
        from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
        where p.id<>me.id and (p.code=q_code or (char_length(q)>=2 and strpos(lower(p.nick),q)>0))
        order by (p.code is distinct from q_code), p.nick, p.code
        limit 20
      ) v;
    elsif char_length(q_clean) between 2 and 36 then
      select jsonb_agg(v) into result from (
        select p.id,p.code,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
          when l.recipient=me.id then 'incoming' else 'other' end relation
        from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
        where p.id<>me.id and (strpos(lower(p.nick),lower(q))>0 or strpos(lower(p.nick),q_clean)>0)
        order by p.nick, p.code
        limit 20
      ) v;
    end if;

  elsif action='invite' then
    peer := (args->>'peer')::uuid;
    if peer is null or peer = me.id then raise exception 'invalid'; end if;
    if me.last_invite>now()-interval '2 seconds' then raise exception 'slow_down'; end if;
    update jeem.people set last_invite=now() where id=me.id;
    insert into jeem.links(sender,recipient) values(me.id,peer) on conflict do nothing;

  elsif action='accept' then
    peer := (args->>'peer')::uuid;
    if peer is null then raise exception 'invalid'; end if;
    update jeem.links set accepted=true where sender=peer and recipient=me.id;

  elsif action='remove' then
    peer := (args->>'peer')::uuid;
    if peer is null then raise exception 'invalid'; end if;
    delete from jeem.links where (sender=me.id and recipient=peer) or (sender=peer and recipient=me.id);

  elsif action='admin' then
    if me.code is distinct from 0 then raise exception 'forbidden'; end if;
    return jsonb_build_object(
      'summary', (
        select jsonb_build_object(
          'total', count(*),
          'ranked', count(*) filter (where p.ranked),
          'unranked', count(*) filter (where not p.ranked),
          'shared', count(*) filter (where p.share_profile),
          'active_7d', count(*) filter (where p.checkpoint > now() - interval '7 days'),
          'total_seconds', coalesce(sum(p.seconds) filter (where p.ranked), 0),
          'total_plays', coalesce(sum(p.plays) filter (where p.ranked), 0)
        )
        from jeem.people p
      ),
      'users', coalesce((
        select jsonb_agg(v order by v.code asc)
        from (
          select
            p.id,
            p.code,
            p.nick,
            p.avatar,
            p.ranked,
            p.share_profile,
            p.seconds,
            p.plays,
            p.checkpoint,
            coalesce(fc.cnt, 0) as friends_count,
            case
              when p.id = me.id then 'self'
              when l.accepted then 'friend'
              when l.sender = me.id then 'sent'
              when l.recipient = me.id then 'incoming'
              else 'other'
            end as relation
          from jeem.people p
          left join jeem.links l
            on (l.sender = p.id and l.recipient = me.id)
            or (l.recipient = p.id and l.sender = me.id)
          left join (
            select u.person, count(*)::bigint as cnt
            from (
              select sender as person from jeem.links where accepted
              union all
              select recipient as person from jeem.links where accepted
            ) u
            group by u.person
          ) fc on fc.person = p.id
          where (
            coalesce(args->>'filter', 'all') = 'all'
            or (args->>'filter' = 'ranked' and p.ranked)
            or (args->>'filter' = 'unranked' and not p.ranked)
          )
          order by p.code asc
          limit least(500, greatest(1, coalesce((args->>'limit')::integer, 250)))
          offset greatest(0, coalesce((args->>'offset')::integer, 0))
        ) v
      ), '[]'::jsonb)
    );

  else raise exception 'invalid'; end if;
  return coalesce(result,'[]'::jsonb);
end $$;
