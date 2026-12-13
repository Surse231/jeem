-- Bootstrap for a dedicated empty Supabase project. No client table grants.
create schema jeem;
revoke all on schema jeem from public, anon, authenticated;
create table jeem.people (
  id uuid primary key default gen_random_uuid(),
  secret bytea unique not null,
  nick text not null check(char_length(btrim(nick)) between 1 and 32),
  avatar text not null default '' check(length(avatar)<=12000 and (avatar='' or avatar ~ '^data:image/jpeg;base64,[a-zA-Z0-9+/=]+$')),
  ranked boolean not null default false,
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
alter table jeem.people enable row level security;
alter table jeem.links enable row level security;
alter table jeem.messages enable row level security;
alter table jeem.months enable row level security;
revoke all on all tables in schema jeem from public,anon,authenticated;

create function jeem.dispatch(token text, action text, args jsonb) returns jsonb
language plpgsql security definer set search_path = '' as $$
declare
  me jeem.people;
  peer uuid := (args->>'peer')::uuid;
  hashed bytea := sha256(convert_to(token,'UTF8'));
  result jsonb;
  delta integer;
  count_delta integer;
  period_start date := date_trunc('month',now() at time zone 'UTC')::date;
begin
  if token is null or token !~ '^[0-9a-f]{64}$' or octet_length(args::text)>18000 then raise exception 'invalid'; end if;
  if action='create' then
    insert into jeem.people(secret,nick,avatar) values(hashed,btrim(args->>'nick'),coalesce(args->>'avatar',''));
  end if;
  select * into me from jeem.people where secret=hashed for no key update;
  if me.id is null then raise exception 'unknown_key'; end if;
  if action='profile' then
    update jeem.people set nick=btrim(args->>'nick'),avatar=coalesce(args->>'avatar',avatar),
      ranked=(args->>'ranked')::boolean,
      checkpoint=case when ranked then checkpoint else now() end where id=me.id returning * into me;
  end if;
  if action in ('create','me','profile') then
    return jsonb_build_object('id',me.id,'nick',me.nick,'avatar',me.avatar,'ranked',me.ranked);
  elsif action='listen' then
    if not me.ranked then return jsonb_build_object('ranked',false); end if;
    delta:=least(120,greatest(0,(args->>'seconds')::integer),floor(extract(epoch from now()-me.checkpoint))::integer);
    count_delta:=least(greatest(0,(args->>'plays')::integer),greatest(0,((me.seconds+delta)/30-me.plays)::integer),4);
    update jeem.people set seconds=seconds+delta, plays=plays+count_delta,checkpoint=now() where id=me.id;
    insert into jeem.months values(me.id,period_start,delta,count_delta)
      on conflict(person,period) do update set seconds=jeem.months.seconds+delta,plays=jeem.months.plays+count_delta;
    return jsonb_build_object('ranked',true);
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
        when l.recipient=me.id then 'incoming' else 'other' end relation,
        exists(select 1 from jeem.messages where sender=p.id and recipient=me.id and not seen) unread
      from jeem.people p left join jeem.links l on (l.sender=p.id and l.recipient=me.id) or (l.recipient=p.id and l.sender=me.id)
      where p.id<>me.id and ((action='friends' and l.sender is not null) or (action='find' and
        char_length(btrim(args->>'query')) between 2 and 36 and (strpos(lower(p.nick),lower(btrim(args->>'query')))>0
          or starts_with(p.id::text,lower(btrim(args->>'query'))))))
      order by unread desc,p.nick,p.id limit case when action='find' then 20 else null end
    ) v;
  elsif action='invite' then
    if me.last_invite>now()-interval '2 seconds' then raise exception 'slow_down'; end if;
    update jeem.people set last_invite=now() where id=me.id;
    insert into jeem.links(sender,recipient) values(me.id,peer) on conflict do nothing;
  elsif action='accept' then
    update jeem.links set accepted=true where sender=peer and recipient=me.id;
  elsif action='remove' then
    delete from jeem.links where (sender=me.id and recipient=peer) or (sender=peer and recipient=me.id);
  elsif action in ('send','chat') then
    perform 1 from jeem.links where accepted and ((sender=me.id and recipient=peer) or (sender=peer and recipient=me.id)) for share;
    if not found then raise exception 'friends_only'; end if;
    if action='send' then
      if me.last_send>now()-interval '600 milliseconds' then raise exception 'slow_down'; end if;
      update jeem.people set last_send=now() where id=me.id;
      insert into jeem.messages(sender,recipient,body) values(me.id,peer,btrim(args->>'body'));
    end if;
    with page as (
      select id,sender,body,sent from jeem.messages
      where ((sender=me.id and recipient=peer) or (sender=peer and recipient=me.id))
        and id>coalesce((args->>'after')::bigint,0) and id<coalesce((args->>'before')::bigint,9223372036854775807)
      order by case when args ? 'after' then id else -id end limit 50
    ) select jsonb_agg(page order by id) into result from page;
    update jeem.messages set seen=true where sender=peer and recipient=me.id and not seen
      and id in (select (v->>'id')::bigint from jsonb_array_elements(result) v);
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
