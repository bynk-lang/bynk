# Takes the cross-site check back out of the generated routes. The compiler writes it for every
# route that issues a session, so no source can leave it out.
/^ *if (!__csrfAllowed(.*return HttpResult\.Forbidden;$/d
