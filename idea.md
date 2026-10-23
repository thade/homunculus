# homunculus - an LLM powered shell swiss-army knife

Idea: a little shell utility for performing shell tasks that is driven by natural language from the user.  An llm takes the command, creates a bash command to fullfill it, 
and presents it to the user.  The user ok's it with one keypress (or with another can ask for changes).  Possibly there could be different modes, like dry run, read-only, etc.

I also like the idea of having a store of knowledge about the current computer, maybe in ~/.homunculus, that includes the desired best practices for sysadmin on the current host, common tasks, etc.

examples:

```
$ hm "find mp3's from the last 3 years in my home folder"

$ hm "list all the movies in this dir"

$ hm c[ontinue] "convert them all the mp4"

$ hm "open up port 8888 on the firewall"

```


