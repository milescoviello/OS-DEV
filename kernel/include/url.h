#pragma once

int url_host_port(const char *hostport, char *host, int hostsz, int defport);
void url_request_path(const char *path, char *out, int outsz);
