# List of Upcoming Features

- [x] create a config folder in ~/.config/deep-research/config.yml, and add a default config file with default values. Move .env to the config file.
- [x] Cache Search Results (~/.config/deep-research/cache/search.db sqlite database)
  - [x] Set min cache timemout constant
  - [x] Set max cache timemout constant
  - [x] Dynamic Cache timeout based on search results
- [x] Outputs written to a file if --output-file is provided, in markdown format. If the file already exists, postfix a timestamp to the filename.
- [x] Alter the default output, use a rattatui TUI to display the results. While the process is running, the tui should show what search is currently being performed or url being read, content should be formatted and shown in a light gray scrollable area. When the process is complete, the tui should show markdown formatted results in a scrollable area with a separate section displaying the searches performed and the urls read. Pressing Esc should show a confirmation prompt to exit the tui. Pressing escape again should exit the program. Pressing ctrl+s should prompt the user for a filename to save the results to.

- [x] If config searxng.prefer_searxng is true, use searxng for searches instead of search providers. check if docker exists. if it does, start searxng like this: `docker run --name searxng -p 8888:8080 -v "/home/nemesarial/.config/deep-research/searxng/data/:/var/cache/searxng/" -v "/home/nemesarial/.config/deep-research/searxng/config/:/etc/searxng/" docker.io/searxng/searxng:latest`. pick a port that is not in use instead of just using 8888. where /home/nemesarial, replace that with the home directory of the user running the program. make sure the folders already exist and are writable by the user running the program. the default settings currently in tmp/settings.yml should be copied to the .config/deep-research/searxng/config/settings.yml file before the docker container is started. the tmp folder is not the correct place to store the settings.yml file for embedding into the deep-research program, move it to an appropriate location for future builds. poll localhost:8888/healthz until it returns 200 or until searxng.startup_timeout_secs is reached. if searxng is not ready by then, continue with the configured search providers. if no search providers are configured, display an error message and exit. Searxng can be searched using http://localhost:8888/search?q=[query]&language=auto&time_range=&safesearch=0&categories=general&format=json. for more information on the search parameters, see https://docs.searxng.org/dev/search_api.html honor the searxng config settings and constraints separate from the deep-research config.


- [x] In addition to max_tool_calls, add max_search_results, max_searches, max_url_reads and support for these contstraints. (max_searches and max_url_reads are enforced per-run in the agent loop; max_search_results clamps per-query results.)

- [ ] Cache Site Content (~/.config/deep-research/cache/content.db sqlite database)
  - [ ] Dynamic Cache timeout based on site content
  - [ ] Set min cache timemout constant
  - [ ] Set max cache timemout constant
- [ ] Store urls with read errors to avoid them in the future. (~/.config/deep-research/cache/urls.db sqlite database)
  - [ ] config structure to decide how long to store error urls based on error code
- [ ] Store domains with read errors to avoid them in the future. (~/.config/deep-research/cache/urls.db sqlite database)
  - [ ] After a configurable number of errors on a domain, add it to the blacklist.
  - [ ] configurable blacklist expiration time
- [ ] For each domain where content is read, assess the quality of the content and adjust a moving score for the domain.

#ice-box

- after search, filter results removing domains and urls that are already in the cache or errors list
