-- Version 4 (FEAT-002/WP-018): the terminal view reads each team's mail, every state, newest
-- first and a page at a time, through this, however much mail other teams hold.
CREATE INDEX mail_team ON mail (team, id);
