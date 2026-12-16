-- Bootstrap for a dedicated empty Supabase project. No client table grants.
create schema jeem;
revoke all on schema jeem from public, anon, authenticated;
create table jeem.people (
  id uuid primary key default gen_random_uuid(),
  secret bytea unique not null,
  nick text not null check(char_length(btrim(nick)) between 1 and 32),
  avatar text not null default '' check(length(avatar)<=12000 and (avatar='' or avatar ~ '^data:image/jpeg;base64,[a-zA-Z0-9+/=]+$')),
  ranked boolean not null default false,
  share_profile boolean not null default false,
  showcase jsonb not null default '{}'::jsonb check(jsonb_typeof(showcase)='object' and octet_length(showcase::text)<=12000),
  showcase_at timestamptz,
  seconds bigint not null default 0, plays bigint not null default 0,
  checkpoint timestamptz not null default now(),
  last_send timestamptz, last_invite timestamptz
);
create table jeem.links (
  sender uuid references jeem.people on delete cascade,
  recipient uuid references jeem.people on delete cascade,
  accepted boolean not null default false,
  primary key(sender,recipient), check(sender<>recipient)
);
create unique index one_link on jeem.links(least(sender,recipient),greatest(sender,recipient));
create index received on jeem.links(recipient);
create table jeem.messages (
  id bigint generated always as identity primary key,
  sender uuid not null references jeem.people on delete cascade,
  recipient uuid not null references jeem.people on delete cascade,
  body text not null check(char_length(btrim(body)) between 1 and 1500),
  sent timestamptz not null default now(), seen boolean not null default false
);
create index conversation on jeem.messages(sender,recipient,id);
create index unread on jeem.messages(recipient,sender) where not seen;
create table jeem.months (
  person uuid references jeem.people on delete cascade, period date,
  seconds bigint not null default 0, plays bigint not null default 0, primary key(person,period)
);
create index people_ranked_top on jeem.people(seconds desc,plays desc,id) where ranked and seconds>0;
create index months_period_top on jeem.months(period,seconds desc,plays desc,person) where seconds>0;
alter table jeem.people enable row level security;
alter table jeem.links enable row level security;
alter table jeem.messages enable row level security;
alter table jeem.months enable row level security;
revoke all on all tables in schema jeem from public,anon,authenticated;

create function jeem.dispatch(token text, action text, args jsonb) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  me jeem.people;
  target jeem.people;
  peer uuid := (args->>'peer')::uuid;
  hashed bytea := sha256(convert_to(token,'UTF8'));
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
begin
  if token is null or token !~ '^[0-9a-f]{64}$' or octet_length(args::text)>18000 then raise exception 'invalid'; end if;
  if action='create' then
    insert into jeem.people(secret,nick,avatar) values(hashed,btrim(args->>'nick'),coalesce(args->>'avatar',''));
  end if;
  select * into me from jeem.people where secret=hashed for no key update;
  if me.id is null then raise exception 'unknown_key'; end if;
  if action='profile' then
    update jeem.people set
      nick=btrim(args->>'nick'),
      avatar=coalesce(args->>'avatar',avatar),
      ranked=(args->>'ranked')::boolean,
      share_profile=coalesce((args->>'share_profile')::boolean, share_profile),
      showcase=case when coalesce((args->>'share_profile')::boolean, share_profile) then showcase else '{}'::jsonb end,
      checkpoint=case when ranked then checkpoint else now() end
    where id=me.id returning * into me;
  end if;
  if action in ('create','me','profile') then
    return jsonb_build_object(
      'id',me.id,'nick',me.nick,'avatar',me.avatar,'ranked',me.ranked,'share_profile',me.share_profile
    );
  elsif action='listen' then
    if not me.ranked then return jsonb_build_object('ranked',false); end if;
    delta:=least(120,greatest(0,(args->>'seconds')::integer),floor(extract(epoch from now()-me.checkpoint))::integer);
    count_delta:=least(greatest(0,(args->>'plays')::integer),greatest(0,((me.seconds+delta)/30-me.plays)::integer),4);
    update jeem.people set seconds=seconds+delta, plays=plays+count_delta,checkpoint=now() where id=me.id;
    insert into jeem.months values(me.id,period_start,delta,count_delta)
      on conflict(person,period) do update set seconds=jeem.months.seconds+delta,plays=jeem.months.plays+count_delta;
    return jsonb_build_object('ranked',true);
  elsif action='showcase' then
    if not me.share_profile then return jsonb_build_object('share_profile',false); end if;
    if me.showcase_at is not null and me.showcase_at > now() - interval '30 seconds' then
      return jsonb_build_object('ok',true,'throttled',true);
    end if;
    if jsonb_typeof(args->'data') <> 'object' or octet_length((args->'data')::text) > 12000 then
      raise exception 'invalid';
    end if;
    update jeem.people set showcase=args->'data', showcase_at=now() where id=me.id;
    return jsonb_build_object('ok',true);
  elsif action='peer' then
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
    select count(*) into friends_cnt from jeem.links l where l.accepted and (l.sender=target.id or l.recipient=target.id);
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
      'id', target.id, 'nick', target.nick, 'avatar', target.avatar,
      'relation', rel, 'ranked', target.ranked, 'share_profile', target.share_profile,
      'friends_count', friends_cnt,
      'seconds', case when target.ranked or target.id = me.id then target.seconds else null end,
      'plays', case when target.ranked or target.id = me.id then target.plays else null end,
      'month_seconds', case when target.ranked or target.id = me.id then m_sec else null end,
      'month_plays', case when target.ranked or target.id = me.id then m_plays else null end,
      'place_all', all_place, 'place_month', month_place,
      'showcase', case when target.share_profile and (rel in ('self','friend') or target.ranked) then target.showcase else null end,
      'showcase_at', case when target.share_profile and (rel in ('self','friend') or target.ranked) then target.showcase_at else null end
    );
  elsif action='top' then
    with totals as (
      select p.id,p.nick,p.avatar,case when args->>'period'='month' then m.seconds else p.seconds end seconds,
        case when args->>'period'='month' then m.plays else p.plays end plays
      from jeem.people p left join jeem.months m on m.person=p.id and m.period=period_start where p.ranked
    ), board as (select *,row_number() over(order by seconds desc,plays desc,id) place from totals where seconds>0)
    select jsonb_agg(b order by place) into result from board b where place<=30 or id=me.id;
  elsif action in ('find','friends') then
    select jsonb_agg(v) into result from (
      select p.id,p.nick,p.avatar,case when l.accepted then 'friend' when l.sender=me.id then 'sent'
        when l.recipient=me.id then 'incoming' else 'other' end relation
      from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
      where p.id<>me.id and ((action='friends' and l.sender is not null) or (action='find' and
        char_length(btrim(args->>'query')) between 2 and 36 and (strpos(lower(p.nick),lower(btrim(args->>'query')))>0
          or starts_with(p.id::text,lower(btrim(args->>'query'))))))
      order by p.nick,p.id limit case when action='find' then 20 else null end
    ) v;
  elsif action='invite' then
    if me.last_invite>now()-interval '2 seconds' then raise exception 'slow_down'; end if;
    update jeem.people set last_invite=now() where id=me.id;
    insert into jeem.links(sender,recipient) values(me.id,peer) on conflict do nothing;
  elsif action='accept' then
    update jeem.links set accepted=true where sender=peer and recipient=me.id;
  elsif action='remove' then
    delete from jeem.links where (sender=me.id and recipient=peer) or (sender=peer and recipient=me.id);
  else raise exception 'invalid'; end if;
  return coalesce(result,'[]'::jsonb);
end $$;
revoke all on function jeem.dispatch(text,text,jsonb) from public;
grant usage on schema jeem to anon;
grant execute on function jeem.dispatch(text,text,jsonb) to anon;
create function public.jeem_social(token text, action text, args jsonb) returns jsonb
language sql security invoker set search_path='' as $$
  select jeem.dispatch(token,action,args)
$$;
revoke all on function public.jeem_social(text,text,jsonb) from public, authenticated;
grant execute on function public.jeem_social(text,text,jsonb) to anon;
