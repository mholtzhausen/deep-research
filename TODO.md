# List of Upcoming Features

- [x] create a config folder in ~/.config/deep-research/config.yml, and add a default config file with default values. Move .env to the config file.
- [ ] Cache Search Results (~/.config/deep-research/cache/search.db sqlite database)
  - [ ] Set min cache timemout constant
  - [ ] Set max cache timemout constant
  - [ ] Dynamic Cache timeout based on search results
- [ ] Outputs written to a file if --output-file is provided, in markdown format. If the file already exists, postfix a timestamp to the filename.
- [ ] Display the answer in the terminal if unless --file-only is provided, and format + color markdown output, unless --raw is provided, then just print the raw text.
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
